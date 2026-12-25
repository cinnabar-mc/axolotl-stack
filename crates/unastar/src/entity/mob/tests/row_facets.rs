//! Shared behaviour on the mobs and projectiles the other tables leave out,
//! because each needs a goal, a state or a scene its definition alone does not
//! give it. Every test runs the actor its parity row names.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::DataItemEntryPayload;
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::drowned::{pool, summon};
use super::facets::{Arena, SURFACE, arena, block, floor};
use super::pets::{flag, wait};
use super::rabbit::field;
use super::raiders::{RAIDERS, health, hit, still, target, tough_player, without};
use super::spawnable_facets::{assert_moves, power_piston};
use super::villager::fire;
use crate::entity::components::{AirSupply, GameMode, Health, PhysicsBody, Position, Velocity};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::properties::{ActorProperties, NamedPropertyValue};
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::attributes::KnockbackResistance;
use crate::entity::mob::boss::wither::Growing;
use crate::entity::mob::components::raider::CelebrateGoal;
use crate::entity::mob::components::spell::SummonEntityGoal;
use crate::entity::mob::components::swim::{FlockingConfig, RandomSwimGoal};
use crate::entity::mob::components::{
    AttackConfig, AutoStepConfig, AvoidMobTypeGoal, EnvironmentSensorConfig, FollowMobGoal,
    FreezingImmune, HighestDamageGoal, HurtByTargetGoal, KnockbackRules, MeleeAttackGoal,
    NearestAttackableTargetGoal, PanicGoal, PrioritizedTargetGoal, RandomFlyGoal, RandomHoverGoal,
    RandomLookAroundGoal, RandomStrollGoal, TeleportConfig,
};
use crate::entity::mob::environment::exposure::Freezing;
use crate::entity::mob::events::is_family;
use crate::entity::mob::state::{AttackTarget, Dead, LastHurt};
use crate::entity::mob::*;
use crate::entity::projectile::ProjectileFlight;
use crate::entity::projectile::eye;
use crate::entity::projectile::firework::{Fireworks, launch_free};
use crate::entity::riding::{Boarding, Refusal, mount, mount_of};
use crate::server::game::world_stack;
use crate::world::rules::{Difficulty, GameRules};

const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
const COW: &str = "minecraft:cow";
const EYE: &str = "minecraft:eye_of_ender_signal";
const ROCKET: &str = "minecraft:fireworks_rocket";

/// The one actor of `identifier`.
pub(super) fn only(a: &mut Arena, identifier: &str) -> Entity {
    let world = a.world();
    let found: Vec<Entity> = world
        .query::<(Entity, &MobKind)>()
        .iter(world)
        .filter(|(_, kind)| kind.0.identifier.as_ref() == identifier)
        .map(|(entity, _)| entity)
        .collect();
    assert_eq!(found.len(), 1, "{identifier}");
    found[0]
}

/// A projectile of `owner` at `feet` flying at `velocity`.
fn shot(a: &mut Arena, actor: &str, owner: Entity, feet: DVec3, velocity: DVec3) -> Entity {
    let world = a.world();
    let projectile = spawn_mob(world, actor, feet, 0.0, SpawnCause::Spawned)
        .unwrap_or_else(|error| panic!("{actor}: {error}"));
    world.entity_mut(projectile).insert(Velocity(velocity));
    let mut flight = world.get_mut::<ProjectileFlight>(projectile).unwrap();
    flight.owner = Some(owner);
    projectile
}

/// Tick until `projectile` is gone; what the player was sent of its last tick.
fn land(a: &mut Arena, projectile: Entity) -> Vec<McpePacketData> {
    for _ in 0..60 {
        a.packets();
        a.ticks(1);
        if a.world().get_entity(projectile).is_err() {
            return a.packets();
        }
    }
    panic!("the projectile never landed");
}

/// Give `mob` the way `hunter` turns on who hurt it and goes for it, instead of
/// what it would do itself, and its `attack`, without which nobody goes for anyone;
/// the player just hurt it. It now walks its own way to the player.
pub(super) fn borrow_hunt(a: &mut Arena, mob: Entity, hunter: &str) {
    let hunter = a.adult(hunter, GROUND);
    let player = a.player;
    let world = a.world();
    let turns = world.get::<HurtByTargetGoal>(hunter).unwrap().clone();
    let goes = world.get::<MeleeAttackGoal>(hunter).unwrap().clone();
    let deals = world.get::<AttackConfig>(hunter).unwrap().clone();
    world.despawn(hunter);
    world
        .entity_mut(mob)
        .insert((turns, goes, deals))
        .remove::<(
            AvoidMobTypeGoal,
            NearestAttackableTargetGoal,
            PanicGoal,
            PrioritizedTargetGoal,
            RandomLookAroundGoal,
            RandomStrollGoal,
            SummonEntityGoal,
        )>();
    let blow = hit(1.0, ActorDamageCause::EntityAttack, Some(player));
    combat::hurt_mob(world, mob, blow);
}

// ----- how mobs move -----

/// `variable_max_auto_step`, `jump.static`: a mob that steps up a whole block
/// walks out of a pit without a jump. With the step every other mob has it
/// jumps out, 0.42 in the first tick.
#[test]
fn mobs_with_a_high_step_walk_out_of_a_pit_and_jump_without_it() {
    let grass = block("minecraft:grass_block");
    for identifier in [
        "minecraft:enderman",
        "minecraft:creaking",
        "minecraft:camel",
        "minecraft:camel_husk",
    ] {
        for steps in [true, false] {
            let mut a = arena(700, Difficulty::Normal, GameMode::Creative, move |pos| {
                let pit = (-1..=1).contains(&pos.x) && (-1..=1).contains(&pos.z);
                (pos.y == 64 && !pit).then_some(grass)
            });
            a.move_player(DVec3::new(-14.5, SURFACE + 1.0, -14.5));
            let mob = a.adult(identifier, GROUND);
            without::<TeleportConfig>(&mut a, mob);
            if !steps {
                without::<AutoStepConfig>(&mut a, mob);
                let mut body = a.world().get_mut::<PhysicsBody>(mob).unwrap();
                body.step_height = constants::MOB_STEP_HEIGHT;
            }
            let (mut before, mut jumped) = (a.feet(mob).y, false);
            wait(&mut a, 6000, identifier, |a| {
                let rise = a.feet(mob).y - before;
                before += rise;
                jumped |= (rise - 0.42).abs() < 1.0e-3;
                before >= SURFACE + 1.0 - 1.0e-9
            });
            assert_eq!(jumped, !steps, "{identifier}, its own step: {steps}");
        }
    }
}

/// `water_movement`: a panda keeps the authored 0.98 of its way through the
/// water a tick, as BDS's polar bear does, where a cow keeps 0.8.
#[test]
fn a_panda_glides_through_water() {
    for (identifier, kept) in [("minecraft:panda", 0.98), (COW, 0.8)] {
        let mut a = pool(701, GameMode::Creative, false);
        let mob = still(&mut a, identifier, DVec3::new(11.5, 66.0, 0.5));
        a.world().get_mut::<Velocity>(mob).unwrap().0 = DVec3::X * 0.2;
        let mut at = a.feet(mob).x;
        let steps = [0; 4].map(|_| {
            a.ticks(1);
            let step = a.feet(mob).x - at;
            at += step;
            step
        });
        for pair in steps.windows(2) {
            let share = pair[1] / pair[0];
            assert!((share - kept).abs() < 1.0e-6, "{identifier}: {steps:?}");
        }
    }
}

/// `leashable` of the mobs that fly or swim: past the 4 blocks of its lead each
/// goes after its holder by itself, before the lead would pull it.
#[test]
fn leashed_fliers_and_swimmers_go_after_their_holder() {
    for (identifier, swims) in [
        ("minecraft:allay", false),
        ("minecraft:bee", false),
        ("minecraft:parrot", false),
        ("minecraft:axolotl", true),
        ("minecraft:dolphin", true),
    ] {
        let (mut a, at) = if swims {
            let a = pool(717, GameMode::Creative, false);
            (a, DVec3::new(8.0, 66.0, 0.5))
        } else {
            (
                field(717, GameMode::Creative, 1, |_| None),
                GROUND + DVec3::Y,
            )
        };
        a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
        let mob = a.adult(identifier, at);
        a.world().entity_mut(mob).remove::<(
            FlockingConfig,
            FollowMobGoal,
            RandomFlyGoal,
            RandomHoverGoal,
            RandomStrollGoal,
            RandomSwimGoal,
        )>();
        // A holder that stays where it is, in the water too.
        let holder = still(&mut a, COW, at + DVec3::X * 6.0);
        assert!(leash::attach(a.world(), mob, holder), "{identifier}");
        let came = (0..300).any(|_| {
            let world = a.world();
            world.get_mut::<Position>(holder).unwrap().0 = at + DVec3::X * 6.0;
            world.get_mut::<Velocity>(holder).unwrap().0 = DVec3::ZERO;
            a.ticks(1);
            a.feet(mob).distance(at + DVec3::X * 6.0) < 3.0
        });
        assert!(came, "{identifier} is at {}", a.feet(mob));
    }
}

/// The published `hard_distance`: a mob whose lead is stretched past it gets off
/// what it rides, and may not get on there.
#[test]
fn a_short_lead_keeps_a_mob_out_of_a_vehicle() {
    let mut a = field(718, GameMode::Creative, 1, |_| None);
    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    let holder = still(&mut a, COW, GROUND);
    let pig = still(&mut a, "minecraft:pig", GROUND + DVec3::X * 2.0);
    let near = a.adult("minecraft:minecart", GROUND + DVec3::X * 3.0);
    let far = a.adult("minecraft:minecart", GROUND + DVec3::X * 9.0);
    assert!(leash::attach(a.world(), pig, holder));
    let world = a.world();
    let boarded = mount(world, pig, far, Boarding::Placed);
    assert_eq!(boarded, Err(Refusal::Leashed));
    assert_eq!(mount(world, pig, near, Boarding::Placed), Ok(()));
    a.ticks(5);
    assert_eq!(mount_of(a.world(), pig), Some(near), "within its length");
    a.world().get_mut::<Position>(near).unwrap().0 = GROUND + DVec3::X * 9.0;
    a.ticks(3);
    assert_eq!(mount_of(a.world(), pig), None, "past it");
    assert!(a.world().get::<leash::Leashed>(pig).is_some());
}

// ----- targets and moods -----

/// `follow_range` of mobs whose own goals never ask for it: nothing in the
/// definitions of the allay, sniffer and happy ghast gives them a target, the
/// creaking's sensor lets go of one 24 blocks away, and the phantom's goal has a
/// radius of its own. With a blaze's `behavior.hurt_by_target` each keeps who
/// hit it within its range.
#[test]
fn a_borrowed_target_goal_goes_by_each_mobs_follow_range() {
    for (identifier, distance, kept) in [
        ("minecraft:happy_ghast", 14.0, true),
        ("minecraft:happy_ghast", 20.0, false),
        ("minecraft:creaking", 28.0, true),
        ("minecraft:creaking", 36.0, false),
        ("minecraft:sniffer", 52.0, true),
        ("minecraft:phantom", 52.0, true),
        ("minecraft:allay", 52.0, true),
        ("minecraft:villager_v2", 52.0, true),
    ] {
        let mut a = field(702, GameMode::Creative, 2, |_| None);
        let blaze = a.adult("minecraft:blaze", GROUND);
        let goal = a.world().get::<HurtByTargetGoal>(blaze).unwrap().clone();
        a.world().despawn(blaze);
        let home = DVec3::new(-15.5, SURFACE, 0.5);
        let mob = a.adult(identifier, home);
        a.world().entity_mut(mob).insert(goal).remove::<(
            EnvironmentSensorConfig,
            NearestAttackableTargetGoal,
            PanicGoal,
            RandomHoverGoal,
            RandomStrollGoal,
        )>();
        let cow = still(&mut a, COW, home + DVec3::X * 12.0);
        a.ticks(1);
        // A creaking has one health.
        a.world().entity_mut(mob).insert(Health::new(100.0));
        let blow = hit(1.0, ActorDamageCause::EntityAttack, Some(cow));
        combat::hurt_mob(a.world(), mob, blow);
        a.ticks(2);
        assert_eq!(target(&mut a, mob), Some(cow), "{identifier} near");
        let from = a.feet(mob);
        a.world().get_mut::<Position>(cow).unwrap().0 =
            DVec3::new(from.x + distance, SURFACE, from.z);
        a.ticks(5);
        assert_eq!(
            target(&mut a, mob),
            kept.then_some(cow),
            "{identifier}, {distance} blocks away"
        );
    }
}

/// `behavior.celebrate`: when its village has lost, each raider jumps every 1 to
/// 3.5 seconds and cheers every 2 to 7, for 30 seconds.
#[test]
fn every_raider_celebrates_for_half_a_minute() {
    for identifier in RAIDERS {
        let mut a = field(703, GameMode::Creative, 1, |_| None);
        let mob = summon(&mut a, identifier, "minecraft:spawn_for_raid", GROUND, 0.0);
        without::<RandomStrollGoal>(&mut a, mob);
        a.ticks(5);
        fire(&mut a, mob, "minecraft:start_celebrating");
        a.packets();
        let (mut jumps, mut cheers, mut lasted) = (0, 0, 0);
        let mut airborne = false;
        while lasted < 700 {
            a.ticks(1);
            if a.world().get::<CelebrateGoal>(mob).is_none() {
                break;
            }
            lasted += 1;
            let up = a.feet(mob).y > SURFACE + 0.3;
            jumps += u32::from(up && !airborne);
            airborne = up;
            cheers += a
                .packets()
                .iter()
                .filter(|packet| {
                    matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                        if &*sound.sound_event == "celebrate")
                })
                .count();
        }
        assert!((598..=606).contains(&lasted), "{identifier}: {lasted}");
        assert!(
            (8..=30).contains(&jumps),
            "{identifier} jumps {jumps} times"
        );
        assert!((4..=15).contains(&cheers), "{identifier} cheers {cheers}");
    }
}

/// `behavior.hurt_by_target` of the wither, whose `wither_target_highest_damage`
/// is before it: without that one it turns on who hurt it.
#[test]
fn a_wither_turns_on_who_hurt_it() {
    let mut a = field(717, GameMode::Creative, 1, |_| None);
    let wither = a.adult("minecraft:wither", GROUND);
    // It starts with one health and grows beyond harm.
    a.world().entity_mut(wither).insert(Health::new(300.0));
    a.world().entity_mut(wither).remove::<(
        Growing,
        HighestDamageGoal,
        NearestAttackableTargetGoal,
        RandomStrollGoal,
    )>();
    let cow = still(&mut a, COW, GROUND + DVec3::X * 6.0);
    a.ticks(2);
    assert_eq!(target(&mut a, wither), None);
    let blow = hit(1.0, ActorDamageCause::EntityAttack, Some(cow));
    combat::hurt_mob(a.world(), wither, blow);
    a.ticks(2);
    assert_eq!(target(&mut a, wither), Some(cow));
}

/// The breeze's `environment_sensor`: it plays its idle sound on the ground
/// until it has a target there, and again once that is gone.
#[test]
fn a_breeze_with_a_target_stops_its_idle_sound() {
    let mut a = field(704, GameMode::Creative, 1, |_| None);
    let breeze = still(&mut a, "minecraft:breeze", GROUND);
    let cow = still(&mut a, COW, GROUND + DVec3::X * 6.0);
    let idle = |a: &mut Arena| {
        let properties = a.world().get::<ActorProperties>(breeze).unwrap();
        properties.named_values().any(|(name, value)| {
            name == "minecraft:is_playing_idle_ground_sound"
                && matches!(value, NamedPropertyValue::Bool(true))
        })
    };
    a.ticks(5);
    assert!(idle(&mut a), "it is calm");
    a.world().entity_mut(breeze).insert(AttackTarget(cow));
    a.ticks(3);
    assert!(!idle(&mut a), "it has a target");
    a.world().entity_mut(breeze).remove::<AttackTarget>();
    a.ticks(3);
    assert!(idle(&mut a), "it is calm again");
}

/// `behavior.tempt` and `behavior.panic` of a ghastling: it comes to a snowball
/// and flees from what hurt it.
#[test]
fn a_ghastling_comes_for_a_snowball_and_flees_when_hurt() {
    for (tempted, hurt) in [(true, false), (false, true), (false, false)] {
        let mut a = field(705, GameMode::Creative, 1, |_| None);
        let start = GROUND + DVec3::Y;
        let baby = a.spawn("minecraft:happy_ghast", start, true);
        a.world()
            .entity_mut(baby)
            .remove::<(FollowMobGoal, RandomHoverGoal)>();
        let player = GROUND + DVec3::X * 12.0;
        a.move_player(player);
        if tempted {
            a.hold("minecraft:snowball", 1);
        }
        a.ticks(5);
        if hurt {
            let blow = hit(1.0, ActorDamageCause::EntityAttack, None);
            combat::hurt_mob(a.world(), baby, blow);
        }
        let (mut nearest, mut farthest) = (f64::MAX, 0.0f64);
        for _ in 0..300 {
            a.ticks(1);
            let feet = a.feet(baby);
            nearest = nearest.min(feet.distance(player));
            farthest = farthest.max(feet.distance(start));
        }
        assert_eq!(nearest < 5.0, tempted, "{nearest} from the snowball");
        assert_eq!(farthest > 2.0, tempted || hurt, "it went {farthest}");
    }
}

// ----- harm -----

/// `knockback_resistance`: a blow pushes each by the share its value leaves, a
/// happy ghast that stands still under players and a dragon not at all.
#[test]
fn knockback_resistance_takes_its_share_of_a_blow() {
    // What a blow gives one that resists nothing.
    const ALONG: f64 = constants::KNOCKBACK_HORIZONTAL;
    for (identifier, event, resistance) in [
        ("minecraft:breeze", "", 0.0),
        ("minecraft:ravager", "", 0.75),
        ("minecraft:warden", "", 1.0),
        ("minecraft:happy_ghast", "", 0.0),
        ("minecraft:happy_ghast", "minecraft:become_immobile", 1.0),
        ("minecraft:ender_dragon", "", 100.0),
    ] {
        let mut a = field(706, GameMode::Creative, 1, |_| None);
        let mob = a.adult(identifier, GROUND);
        if !event.is_empty() {
            fire(&mut a, mob, event);
        }
        let world = a.world();
        let own = world.get::<KnockbackResistance>(mob).unwrap();
        assert_eq!(f64::from(own.value()), resistance, "{identifier} {event}");
        for resists in [true, false] {
            if !resists {
                world
                    .entity_mut(mob)
                    .remove::<(KnockbackResistance, combat::hit::HurtTimer)>();
            }
            world.get_mut::<Velocity>(mob).unwrap().0 = DVec3::ZERO;
            let feet = world.get::<Position>(mob).unwrap().0;
            let blow = combat::Hit {
                by_player: true,
                knockback_from: Some(feet - DVec3::X * 2.0),
                ..hit(4.0, ActorDamageCause::EntityAttack, None)
            };
            combat::hurt_mob(world, mob, blow);
            let push = world.get::<Velocity>(mob).unwrap().0;
            let share = if resists {
                (1.0 - resistance).max(0.0)
            } else {
                1.0
            };
            assert!(
                (push.x - ALONG * share).abs() < 1.0e-6 && push.z == 0.0,
                "{identifier} {event}: pushed {push} for a share of {share}"
            );
            assert_eq!(push.y > 0.0, share > 0.0, "{identifier} {event}: {push}");
        }
    }
}

/// `freezing_immune`: neither the wither nor the ender dragon freezes in powder
/// snow. Without the component a wither does; the dragon's body passes through
/// blocks and would touch none.
#[test]
fn the_wither_and_the_dragon_do_not_freeze() {
    for (identifier, immunities) in [
        ("minecraft:wither", &[true, false][..]),
        ("minecraft:ender_dragon", &[true]),
    ] {
        for &immune in immunities {
            let snow = block("minecraft:powder_snow");
            let mut a = arena(707, Difficulty::Normal, GameMode::Creative, move |pos| {
                let near = pos.x.abs() <= 8 && pos.z.abs() <= 8;
                (near && (64..=72).contains(&pos.y)).then_some(snow)
            });
            let mut rules = a.world().resource_mut::<GameRules>();
            // A dragon clears its way.
            rules.mob_griefing = false;
            rules.do_mob_spawning = false;
            let mob = still(&mut a, identifier, GROUND);
            if !immune {
                without::<FreezingImmune>(&mut a, mob);
            }
            for _ in 0..30 {
                let world = a.world();
                world.get_mut::<Position>(mob).unwrap().0 = GROUND;
                world.get_mut::<Velocity>(mob).unwrap().0 = DVec3::ZERO;
                a.ticks(1);
            }
            let freezes = a.world().get::<Freezing>(mob).is_some();
            assert_eq!(freezes, !immune, "{identifier}, immune: {immune}");
        }
    }
}

/// `breathable` with the bee's supply of 0: under water it has no air to lose
/// and drowns.
#[test]
fn a_bee_kept_under_water_drowns() {
    let mut a = pool(708, GameMode::Creative, false);
    let feet = DVec3::new(11.5, 66.0, 0.5);
    let bee = still(&mut a, "minecraft:bee", feet);
    assert_eq!(a.world().get::<AirSupply>(bee).unwrap().current_ticks, 0);
    let drowned = (0..400).any(|_| {
        let world = a.world();
        world.get_mut::<Position>(bee).unwrap().0 = feet;
        world.get_mut::<Velocity>(bee).unwrap().0 = DVec3::ZERO;
        a.ticks(1);
        a.world().get::<Dead>(bee).is_some()
    });
    assert!(drowned, "it has {} health left", health(&mut a, bee));
    let cause = a.world().get::<LastHurt>(bee).unwrap().cause;
    assert_eq!(cause, ActorDamageCause::Drowning);
}

// ----- projectiles -----

/// `collision_box`, `type_family` of the projectiles no capture of BDS shows:
/// viewers get the authored box.
#[test]
fn projectiles_only_mobs_shoot_have_their_boxes_and_families() {
    let mut a = floor(709, Difficulty::Normal, GameMode::Creative);
    for (name, size) in [
        ("dragon_fireball", 0.31),
        ("shulker_bullet", 0.625),
        ("wither_skull", 0.15),
        ("wither_skull_dangerous", 0.15),
    ] {
        let at = GROUND + DVec3::Y * 5.0;
        let world = a.world();
        let id = format!("minecraft:{name}");
        let actor = spawn_mob(world, &id, at, 0.0, SpawnCause::Spawned).unwrap();
        let metadata = world.get::<EntityMetadata>(actor).unwrap();
        for key in [ids::RESERVED_053, ids::RESERVED_054] {
            assert!(
                matches!(metadata.get(key),
                    Some(DataItemEntryPayload::DataItemFloatPayload(row)) if row.value == size),
                "{name}: {:?}",
                metadata.get(key)
            );
        }
        for family in ["projectile", name] {
            assert!(is_family(world, actor, family), "{name}: {family}");
        }
        assert!(!is_family(world, actor, "mob"), "{name}");
        world.despawn(actor);
    }
}

/// `pushable_by_block`: a piston pushes a flying eye of ender and a rocket ahead
/// of its head, as it pushes a mob.
#[test]
fn a_piston_pushes_an_eye_of_ender_and_a_rocket() {
    for identifier in [EYE, ROCKET] {
        let mut a = floor(710, Difficulty::Normal, GameMode::Creative);
        // Both are a quarter of a block wide.
        let place = DVec3::new(2.05 + 0.125, SURFACE + 0.25, 0.5);
        let player = a.player;
        let world = a.world();
        if identifier == EYE {
            let stack = world_stack(world, "minecraft:ender_eye", 1).unwrap();
            assert!(eye::throw(world, player, &stack));
        } else {
            let fireworks = Fireworks {
                flight: 3,
                stars: Vec::new(),
            };
            launch_free(world, fireworks, place);
        }
        let actor = only(&mut a, identifier);
        // Held where it is, it has only the piston to move it.
        let halt = |a: &mut Arena, x: f64| {
            let world = a.world();
            world.get_mut::<Position>(actor).unwrap().0 = place.with_x(x);
            world.get_mut::<Velocity>(actor).unwrap().0 = DVec3::ZERO;
        };
        halt(&mut a, place.x);
        power_piston(&mut a, "minecraft:piston");
        let mut ours = vec![place.x];
        for _ in 0..12 {
            halt(&mut a, *ours.last().unwrap());
            a.ticks(1);
            let x = a.feet(actor).x;
            if (x - ours.last().unwrap()).abs() > 1.0e-9 {
                ours.push(x);
            }
        }
        assert_moves(identifier, &ours, &[place.x, 2.625, 3.125], 1.0e-6);
    }
}

/// `apply_knockback_rules` of the egg: it pushes what it hits along as any blow
/// does, and up by no more than 0.1.
#[test]
fn an_egg_hardly_lifts_what_it_hits() {
    let hop = |rules: bool| {
        let mut a = field(711, GameMode::Creative, 1, |_| None);
        let thrower = still(&mut a, COW, GROUND - DVec3::X * 6.0);
        let cow = still(&mut a, COW, GROUND);
        a.ticks(5);
        let from = GROUND + DVec3::new(-3.0, 0.8, 0.0);
        let egg = shot(&mut a, "minecraft:egg", thrower, from, DVec3::X * 1.5);
        if !rules {
            without::<KnockbackRules>(&mut a, egg);
        }
        let mut highest = 0.0f64;
        for _ in 0..30 {
            a.ticks(1);
            highest = highest.max(a.feet(cow).y - SURFACE);
        }
        (a.feet(cow).x - GROUND.x, highest)
    };
    let ((along, up), (plain_along, plain_up)) = (hop(true), hop(false));
    assert!(
        along > 0.3 && up > 0.0 && up < 0.15,
        "{along} along, {up} up"
    );
    assert!(
        plain_along > along && plain_up > 0.8,
        "{plain_along} {plain_up}"
    );
}

/// `particle_on_hit` of the snowball: six puffs where it hits, a mob or the
/// ground.
#[test]
fn a_snowball_bursts_into_six_puffs() {
    for ground in [true, false] {
        let mut a = field(712, GameMode::Creative, 1, |_| None);
        let thrower = still(&mut a, COW, GROUND - DVec3::X * 6.0);
        if !ground {
            still(&mut a, COW, GROUND);
        }
        a.move_player(GROUND + DVec3::Z * 6.0);
        a.ticks(5);
        let (from, way) = if ground {
            (GROUND + DVec3::Y * 2.0, DVec3::NEG_Y)
        } else {
            (GROUND + DVec3::new(-3.0, 0.8, 0.0), DVec3::X)
        };
        let ball = shot(&mut a, "minecraft:snowball", thrower, from, way * 1.2);
        let puffs: Vec<i32> = land(&mut a, ball)
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::LevelEventPacket(event)
                    if event.event_id == constants::PROJECTILE_PARTICLE_LEVEL_EVENT =>
                {
                    Some(event.data)
                }
                _ => None,
            })
            .collect();
        assert_eq!(puffs.len(), 6, "on the ground: {ground}");
        assert!(puffs.iter().all(|data| *data == puffs[0]), "{puffs:?}");
    }
}

/// `projectile` and `explode` of the two wind charges: a direct hit does 1
/// damage. The breeze's bursts with a picture and a sound of its own and pushes
/// who stands near without hurting them.
#[test]
fn wind_charges_hurt_by_one_and_push_who_stands_near() {
    for identifier in [
        "minecraft:wind_charge_projectile",
        "minecraft:breeze_wind_charge_projectile",
    ] {
        let mut a = field(713, GameMode::Creative, 1, |_| None);
        let shooter = still(&mut a, COW, GROUND - DVec3::X * 8.0);
        let struck = still(&mut a, COW, GROUND);
        let near = still(&mut a, COW, GROUND + DVec3::Z * 1.6);
        a.move_player(GROUND + DVec3::Z * 10.0);
        a.ticks(5);
        let full = [struck, near].map(|cow| health(&mut a, cow));
        let from = GROUND + DVec3::new(-3.0, 0.8, 0.0);
        let charge = shot(&mut a, identifier, shooter, from, DVec3::X * 0.7);
        let sent = land(&mut a, charge);
        assert_eq!(full[0] - health(&mut a, struck), 1.0, "{identifier}");
        assert_eq!(health(&mut a, near), full[1], "{identifier}");
        let pushed = a.world().get::<Velocity>(near).unwrap().0;
        assert!(pushed.z > 0.05, "{identifier}: {pushed}");
        let heard = |wanted: &str| {
            sent.iter().any(|packet| {
                matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                    if &*sound.sound_event == wanted)
            })
        };
        let seen = |wanted: i32| {
            sent.iter().any(|packet| {
                matches!(packet, McpePacketData::LevelEventPacket(event)
                    if event.event_id == wanted)
            })
        };
        let breezes = identifier.contains("breeze");
        assert_eq!(heard("breeze_wind_charge.burst"), breezes);
        assert_eq!(heard("wind_charge.burst"), !breezes);
        assert_eq!((seen(3610), seen(3614)), (breezes, !breezes));
    }
}

/// `reflect_on_hurt` with the `reflect_immunity` of a wind charge: a player
/// turns it back, but not in its first half second.
#[test]
fn a_wind_charge_can_be_turned_back_after_half_a_second() {
    use crate::entity::components::Rotation;
    use crate::entity::projectile::reflect::struck_by_player;
    for (ticks, turned) in [(5, false), (12, true)] {
        let mut a = field(714, GameMode::Survival, 1, |_| None);
        let player = tough_player(&mut a);
        let shooter = still(&mut a, COW, GROUND - DVec3::X * 8.0);
        let from = GROUND + DVec3::Y * 1.2;
        let name = "minecraft:wind_charge_projectile";
        let charge = shot(&mut a, name, shooter, from, DVec3::X * 0.1);
        a.ticks(ticks);
        let at = a.feet(charge);
        a.move_player(DVec3::new(at.x + 2.0, SURFACE, at.z));
        // West, back at the shooter.
        let world = a.world();
        *world.get_mut::<Rotation>(player).unwrap() = Rotation::new(90.0, 0.0);
        assert_eq!(struck_by_player(world, player, charge), turned, "{ticks}");
        let velocity = world.get::<Velocity>(charge).unwrap().0;
        assert_eq!(velocity.x < 0.0, turned, "{velocity}");
        let owner = world.get::<ProjectileFlight>(charge).unwrap().owner;
        assert_eq!(owner, Some(if turned { player } else { shooter }));
    }
}

/// `fire_immune`, `not_pickable_from_inside` of the heart's group: only a
/// creaking a heart called shrugs fire off, and no player inside it can hit it.
#[test]
fn a_hearts_creaking_does_not_burn_and_is_not_hit_from_inside() {
    for hearts in [true, false] {
        let mut a = field(715, GameMode::Survival, 1, |_| None);
        let event = if hearts {
            "minecraft:entity_spawned_by_creaking_heart"
        } else {
            "minecraft:entity_spawned"
        };
        let mob = summon(&mut a, "minecraft:creaking", event, GROUND, 0.0);
        without::<MobBrain>(&mut a, mob);
        assert_eq!(flag(&mut a, mob, actor_flags::FIRE_IMMUNE), hearts);
        combat::fire::ignite(a.world(), mob, 100);
        assert_eq!(combat::fire::is_burning(a.world(), mob), !hearts);
        combat::fire::extinguish(a.world(), mob);
        // Inside it, then before it: a hit leaves its mark on either creaking.
        for (beside, meets) in [(0.0, !hearts), (2.0, true)] {
            let world = a.world();
            world.entity_mut(mob).insert(Health::new(100.0));
            world
                .entity_mut(mob)
                .remove::<(LastHurt, combat::hit::HurtTimer)>();
            a.move_player(GROUND - DVec3::X * beside);
            let player = a.player;
            let world = a.world();
            combat::player_attack(world, player, mob, &Default::default());
            let met = world.get::<LastHurt>(mob).is_some();
            assert_eq!(met, meets, "a heart's: {hearts}, {beside} beside it");
        }
    }
}
