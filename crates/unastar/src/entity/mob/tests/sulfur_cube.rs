//! The sulfur cube: its native AddActor, absorbing and giving up blocks, what
//! each kind of block makes of it, kicks and launches, bouncing, floating,
//! splitting, exploding and buckets, driven through the real tick and
//! interaction paths.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{McpePacketData, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, block};
use super::hostile::{assert_add_actor_matches, native};
use super::pets::{flag, held_count, wait};
use super::rabbit::{adult_with_variant, field, others, variant};
use crate::command::context::name_tag;
use crate::entity::components::{
    GameMode, Health, MainInventory, PhysicsBody, PlayerInput, Position, Rotation, Velocity,
};
use crate::entity::definition::properties::ActorProperties;
use crate::entity::mob::components::ball::BallPresets;
use crate::entity::mob::components::body::SteadyUnderway;
use crate::entity::mob::components::explode::{Explode, Fuse};
use crate::entity::mob::components::{HopMovementConfig, KnockbackPower};
use crate::entity::mob::gear::{GearSlot, mainhand, put_in_slot};
use crate::entity::mob::interaction::naming::name_mob;
use crate::entity::mob::mounts::steer::Driven;
use crate::entity::mob::*;
use crate::entity::spawn_item_drop;
use crate::server::game::item_use::fish_bucket;
use crate::server::game::world_stack;
use crate::world::rules::GameRules;

const CUBE: &str = "minecraft:sulfur_cube";
const SMALL: i32 = 1;
const GROWN: i32 = 2;
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
/// Beside a cube at [`GROUND`], in reach of it.
const BESIDE: DVec3 = DVec3::new(-1.5, SURFACE, 0.5);
/// Within the 32 blocks of [`GROUND`] beyond which a mob despawns by chance.
const FAR: DVec3 = DVec3::new(-20.5, SURFACE, -20.5);

/// A block of each archetype.
pub(super) const BLOCKS: [(&str, &str); 12] = [
    ("bouncy", "minecraft:oak_planks"),
    ("regular", "minecraft:clay"),
    ("slow_bouncy", "minecraft:andesite"),
    ("slow_flat", "minecraft:copper_block"),
    ("fast_flat", "minecraft:carved_pumpkin"),
    ("light", "minecraft:white_wool"),
    ("fast_sliding", "minecraft:packed_ice"),
    ("slow_sliding", "minecraft:mycelium"),
    ("sticky", "minecraft:honeycomb_block"),
    ("high_resistance", "minecraft:soul_sand"),
    ("explosive", "minecraft:tnt"),
    ("hot", "minecraft:magma"),
];

pub(super) fn quiet(seed: u64, mode: GameMode, build: impl Fn(IVec3) -> Option<u32>) -> Arena {
    let mut a = field(seed, mode, 2, build);
    a.move_player(FAR);
    a
}

fn archetype(a: &mut Arena, cube: Entity) -> String {
    let properties = a.world().get::<ActorProperties>(cube).unwrap();
    let layout = properties.layout();
    let slot = layout.slot("minecraft:sulfur_cube_archetype").unwrap();
    let value = properties.value(&slot).unwrap();
    layout.enum_value(&slot, value).unwrap().to_owned()
}

pub(super) fn holds(a: &mut Arena, cube: Entity) -> Option<String> {
    mainhand(a.world(), cube).map(|stack| stack.item_id().to_owned())
}

/// Whether the cube hops by itself.
fn hops(a: &mut Arena, cube: Entity) -> bool {
    a.world().get::<HopMovementConfig>(cube).is_some()
}

/// A grown cube at `feet` that has absorbed `item`.
pub(super) fn filled(a: &mut Arena, feet: DVec3, item: &str) -> Entity {
    let cube = adult_with_variant(a, CUBE, feet, GROWN);
    let stack = world_stack(a.world(), item, 1).expect(item);
    a.ticks(1);
    put_in_slot(a.world(), cube, GearSlot::Mainhand, stack);
    wait(a, 5, "a cube with a block", |a| !hops(a, cube));
    let world = a.world();
    world.entity_mut(cube).insert(state::Persistent);
    world.get_mut::<Position>(cube).unwrap().0 = feet;
    world.get_mut::<Velocity>(cube).unwrap().0 = DVec3::ZERO;
    a.ticks(1);
    cube
}

fn magic(damage: f32) -> combat::Hit {
    combat::Hit {
        damage,
        cause: ActorDamageCause::Magic,
        attacker: None,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}

#[test]
fn spawned_sulfur_cube_add_actor_matches_native_summon() {
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.51/operator/summons/sulfur_cube.bin"
    ));
    let mut a = field(1, GameMode::Creative, 1, |_| None);
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    let cube = adult_with_variant(&mut a, CUBE, feet, GROWN);
    assert_add_actor_matches(a.world(), CUBE, cube, &native);
}

/// `interact`, `on_equipment_changed`, `equipment`: a grown cube takes one
/// block from a player's hand and lies still; another block takes its place,
/// the same one does not; shears take it out and it hops again.
#[test]
fn a_cube_takes_swaps_and_gives_up_a_block() {
    let mut a = quiet(2, GameMode::Survival, |_| None);
    let cube = adult_with_variant(&mut a, CUBE, GROUND, GROWN);
    a.ticks(1);
    let give = |a: &mut Arena, item: &str| {
        let feet = a.feet(cube);
        a.move_player(feet - DVec3::X * 1.5);
        a.hold(item, 3);
        a.interact(cube);
        a.ticks(3);
    };
    give(&mut a, "minecraft:sand");
    assert_eq!(holds(&mut a, cube), None, "a block without a kind");
    give(&mut a, "minecraft:andesite");
    assert_eq!(held_count(&mut a), 2);
    assert_eq!(holds(&mut a, cube).as_deref(), Some("minecraft:andesite"));
    assert_eq!(archetype(&mut a, cube), "slow_bouncy");
    assert!(!hops(&mut a, cube));
    give(&mut a, "minecraft:andesite");
    assert_eq!(held_count(&mut a), 3, "it has one already");

    give(&mut a, "minecraft:white_wool");
    assert_eq!(archetype(&mut a, cube), "light");
    assert_eq!(a.take_drops(), [("minecraft:andesite".to_owned(), 1)]);
    assert_eq!(held_count(&mut a), 2);

    give(&mut a, "minecraft:shears");
    assert_eq!(archetype(&mut a, cube), "none");
    assert_eq!(a.take_drops(), [("minecraft:white_wool".to_owned(), 1)]);
    assert!(hops(&mut a, cube));
}

/// Each kind of block has its component group: the property, the push and the
/// `friction_modifier`, `air_drag_modifier` and `bounciness` of the body. A
/// cube that was saved with a block is the same after a reload.
#[test]
fn every_kind_of_block_changes_the_cube_and_lasts_over_a_reload() {
    let mut a = quiet(3, GameMode::Creative, |_| None);
    for (kind, item) in BLOCKS {
        let cube = filled(&mut a, GROUND, item);
        assert_eq!(archetype(&mut a, cube), kind, "{item}");
        let definition = unastar_data::actor_definitions::get(CUBE).unwrap();
        let group = &definition.component_groups[&format!("minecraft:sulfur_cube_{kind}")];
        let authored = |name: &str| group[name]["value"].as_f64().unwrap() as f32;
        let body = *a.world().get::<PhysicsBody>(cube).unwrap();
        let motion = body.motion;
        // `uses_uniform_air_drag`, `variable_max_auto_step`.
        assert_eq!(body.vertical_drag, body.horizontal_drag);
        assert_eq!(body.step_height, 0.0);
        assert!(flag(&mut a, cube, actor_flags::ROTATION_AXIS_ALIGNED));
        assert_eq!(
            [motion.friction, motion.air_drag, motion.bounciness].map(|value| value as f32),
            [
                authored("minecraft:friction_modifier"),
                authored("minecraft:air_drag_modifier"),
                authored("minecraft:bounciness"),
            ],
            "{kind}"
        );
        let world = a.world();
        let record = persistence::encode_for_tests(world, cube);
        world.despawn(cube);
        let cube = persistence::restore_mob(world, &record).unwrap();
        a.packets();
        a.ticks(3);
        assert_eq!(archetype(&mut a, cube), kind);
        assert_eq!(holds(&mut a, cube).as_deref(), Some(item));
        assert!(!hops(&mut a, cube));
        let absorbed = a.packets().into_iter().any(|packet| {
            matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                if sound.sound_event == "absorb_block")
        });
        assert!(!absorbed, "{kind}: a reload is no change");
        a.world().despawn(cube);
    }
}

/// Let the player walk with `velocity` beside a filled cube for a tick: how
/// far the cube moved.
fn walked_into(a: &mut Arena, cube: Entity, velocity: DVec3) -> DVec3 {
    let world = a.world();
    world.get_mut::<Position>(cube).unwrap().0 = GROUND;
    world.get_mut::<Velocity>(cube).unwrap().0 = DVec3::ZERO;
    let player = a.player;
    a.move_player(GROUND - DVec3::X * 0.9);
    a.world().entity_mut(player).insert(PlayerInput {
        velocity,
        ..PlayerInput::default()
    });
    a.ticks(1);
    a.feet(cube) - GROUND
}

/// `pushable_by_entity` in `ball` mode: whoever moves beside a cube pushes it
/// away from themselves by twice 0.3 of their speed, times the block's
/// `push_scale_self`, whichever way they walk; nobody pushes it by standing
/// there, and no claimed speed pushes harder than the preset's fastest. The
/// ways of BDS's cubes are in [`super::cubes_measured`].
#[test]
fn a_player_kicks_a_filled_cube_along() {
    let mut a = quiet(4, GameMode::Survival, |_| None);
    let cube = filled(&mut a, GROUND, "minecraft:clay");
    for speed in [0.28, -0.28] {
        let moved = walked_into(&mut a, cube, DVec3::new(speed, 0.0, 0.0));
        assert!((moved.x - 2.0 * 0.6 * 0.28).abs() < 1.0e-6, "{moved}");
        assert_eq!(moved.z, 0.0);
    }
    let far = walked_into(&mut a, cube, DVec3::new(1.0e30, 0.0, 0.0));
    assert!((far.x - 2.0).abs() < 1.0e-6, "at most 0.5, 4 times: {far}");
    // Standing, and speeds no client has.
    for speed in [0.0, f64::NAN, f64::INFINITY] {
        let moved = walked_into(&mut a, cube, DVec3::new(speed, 0.0, 0.0));
        assert!(moved.length() < 1.0e-9, "{speed} moved it {moved}");
    }
}

/// Hit with what is in the hand.
const KEEP: &str = "keep";

/// The player hits the cube at [`GROUND`] from the west, looking east.
pub(super) fn hit_from_the_west(a: &mut Arena, cube: Entity, weapon: &str, pitch: f32) -> DVec3 {
    let player = a.player;
    a.move_player(BESIDE);
    let world = a.world();
    world.get_mut::<Velocity>(cube).unwrap().0 = DVec3::ZERO;
    world.entity_mut(cube).remove::<combat::hit::HurtTimer>();
    *world.get_mut::<Rotation>(player).unwrap() = Rotation {
        yaw: -90.0,
        head_yaw: -90.0,
        pitch,
    };
    if weapon == KEEP {
        // What the hand holds already.
    } else if weapon.is_empty() {
        let mut inventory = world.get_mut::<MainInventory>(player).unwrap();
        inventory.0.set_item(0, Default::default()).unwrap();
    } else {
        a.hold(weapon, 1);
    }
    combat::player_attack(a.world(), player, cube, &Default::default());
    a.world().get::<Velocity>(cube).unwrap().0
}

/// `damage_sensor` and the player's `apply_knockback_rules`: hits do not hurt
/// a filled cube but send it off, the harder the farther. From inside it
/// cannot be hit (`not_pickable_from_inside`).
#[test]
fn hits_launch_a_filled_cube_and_do_not_hurt_it() {
    let mut a = quiet(5, GameMode::Survival, |_| None);
    let cube = filled(&mut a, GROUND, "minecraft:clay");
    let fist = hit_from_the_west(&mut a, cube, "", 30.0);
    let sword = hit_from_the_west(&mut a, cube, "minecraft:diamond_sword", 30.0);
    assert!(fist.x > 0.05 && fist.y > 0.0, "{fist}");
    assert!(sword.x > 1.5 * fist.x, "{sword} after {fist}");
    let health = a.world().get::<Health>(cube).unwrap();
    assert_eq!(health.current, health.max);

    let player = a.player;
    let world = a.world();
    world.get_mut::<Velocity>(cube).unwrap().0 = DVec3::ZERO;
    world.entity_mut(cube).remove::<combat::hit::HurtTimer>();
    world.get_mut::<Position>(player).unwrap().0 = GROUND + DVec3::Y * 0.5;
    combat::player_attack(world, player, cube, &Default::default());
    assert_eq!(world.get::<Velocity>(cube).unwrap().0, DVec3::ZERO);
}

/// How high the cube with `item` comes again after a fall of five blocks.
fn rebound(a: &mut Arena, item: &str) -> f64 {
    let cube = filled(a, GROUND, item);
    a.world().get_mut::<Position>(cube).unwrap().0 = GROUND + DVec3::Y * 5.0;
    wait(a, 200, "a landing", |a| a.feet(cube).y < SURFACE + 0.01);
    let mut highest = SURFACE;
    for _ in 0..40 {
        a.ticks(1);
        highest = highest.max(a.feet(cube).y);
    }
    // It comes to rest.
    wait(a, 2000, "rest", |a| {
        a.world().get::<Velocity>(cube).unwrap().0.y.abs() < 0.1 && a.feet(cube).y == SURFACE
    });
    a.world().despawn(cube);
    highest - SURFACE
}

/// `bounciness`: planks bounce, honeycomb does not.
#[test]
fn a_filled_cube_bounces_as_its_block_says() {
    let mut a = quiet(6, GameMode::Creative, |_| None);
    let planks = rebound(&mut a, "minecraft:oak_planks");
    let copper = rebound(&mut a, "minecraft:copper_block");
    let honeycomb = rebound(&mut a, "minecraft:honeycomb_block");
    assert!(planks > 2.0, "{planks}");
    assert!(copper > 0.3 && copper < planks / 2.0, "{copper}");
    assert!(honeycomb < 1.0e-9, "{honeycomb}");
}

/// `buoyant`: a cube of planks floats in water, one of copper sinks.
#[test]
fn a_cube_of_planks_floats_and_one_of_copper_sinks() {
    let (stone, water) = (block("minecraft:stone"), block("minecraft:water"));
    let mut a = quiet(7, GameMode::Creative, |pos| {
        let out = pos.x.abs().max(pos.z.abs());
        match (pos.y, out) {
            (64..=67, 0..=3) => Some(water),
            (64..=68, 4) => Some(stone),
            _ => None,
        }
    });
    for (item, floats) in [
        ("minecraft:oak_planks", true),
        ("minecraft:copper_block", false),
    ] {
        let cube = filled(&mut a, GROUND, item);
        a.ticks(300);
        let rise = a.feet(cube).y - SURFACE;
        assert_eq!(rise > 2.8, floats, "{item} at {rise}");
        assert!(rise < 4.0, "{item} at {rise}");
        a.world().despawn(cube);
    }
}

/// A grown cube leaves two small ones with its name, and its block; a small
/// one leaves nothing.
#[test]
fn a_grown_cube_splits_in_two() {
    let mut a = quiet(8, GameMode::Creative, |_| None);
    let cube = filled(&mut a, GROUND, "minecraft:andesite");
    name_mob(a.world(), cube, "Sulphur", None);
    combat::hurt_mob(a.world(), cube, magic(100.0));
    wait(&mut a, 100, "a split", |a| others(a, &[cube]).len() == 2);
    assert_eq!(a.take_drops(), [("minecraft:andesite".to_owned(), 1)]);
    let small = others(&mut a, &[cube]);
    for &cube in &small {
        assert_eq!(variant(a.world(), cube), SMALL);
        assert_eq!(name_tag(a.world(), cube).as_deref(), Some("Sulphur"));
        assert!(hops(&mut a, cube));
        combat::hurt_mob(a.world(), cube, magic(100.0));
    }
    wait(&mut a, 100, "nothing left", |a| others(a, &[]).is_empty());
    assert!(a.take_drops().is_empty());
}

/// `explode`: flint and steel lights a cube of TNT unless `tntExplodes` is
/// off. A lit one keeps its block, and nothing is left of it.
#[test]
fn a_cube_of_tnt_explodes_when_lit() {
    let mut a = quiet(9, GameMode::Survival, |_| None);
    let cube = filled(&mut a, GROUND, "minecraft:tnt");
    a.move_player(BESIDE);
    a.hold("minecraft:flint_and_steel", 1);
    a.world().resource_mut::<GameRules>().tnt_explodes = false;
    a.interact(cube);
    a.ticks(2);
    assert!(a.world().get::<Explode>(cube).is_none());
    a.world().resource_mut::<GameRules>().tnt_explodes = true;
    a.interact(cube);
    a.ticks(2);
    let fuse = a.world().get::<Fuse>(cube).expect("it is lit").remaining;
    assert!((110..=120).contains(&fuse), "{fuse}");
    a.hold("minecraft:shears", 1);
    a.interact(cube);
    a.ticks(1);
    assert!(holds(&mut a, cube).is_some(), "too late");
    a.move_player(FAR);
    wait(&mut a, 125, "an explosion", |a| {
        a.world().get_entity(cube).is_err()
    });
    a.ticks(30);
    assert!(others(&mut a, &[]).is_empty(), "no small cubes");
}

/// A Fire Aspect sword does it no harm and lights it (BDS 1.26.71).
#[test]
fn fire_aspect_lights_a_cube_of_tnt() {
    let mut a = quiet(16, GameMode::Survival, |_| None);
    let cube = filled(&mut a, GROUND, "minecraft:tnt");
    a.hold("minecraft:iron_sword", 1);
    let player = a.player;
    let mut inventory = a.world().get_mut::<MainInventory>(player).unwrap();
    let sword = inventory.0.item(0).unwrap().clone();
    let fire = [(unastar_rules::ids::Enchantment::FireAspect, 1)];
    let sword = crate::item::enchant::with_enchantments(&sword, fire);
    inventory.0.set_item(0, sword).unwrap();
    hit_from_the_west(&mut a, cube, KEEP, 30.0);
    a.move_player(FAR);
    wait(&mut a, 30, "a lit cube", |a| {
        a.world().get::<Explode>(cube).is_some()
    });
}

/// `environment_sensor`: redstone lights it too.
#[test]
fn redstone_lights_a_cube_of_tnt() {
    let mut a = quiet(10, GameMode::Creative, |_| None);
    let cube = filled(&mut a, GROUND, "minecraft:tnt");
    a.ticks(20);
    assert!(a.world().get::<Explode>(cube).is_none());
    let state = block("minecraft:redstone_block");
    crate::server::game::blocks::set_block(a.world(), IVec3::new(1, 64, 0), state, false);
    wait(&mut a, 20, "a lit cube", |a| {
        a.world().get::<Explode>(cube).is_some()
    });
}

/// `area_attack`: a cube of magma burns who touches it, but no other cube with
/// a block; the death of a player has a message of its own.
#[test]
fn a_cube_of_magma_burns_who_touches_it() {
    let mut a = quiet(11, GameMode::Survival, |_| None);
    // The other has its block before it touches magma: an empty cube burns.
    let other = filled(&mut a, GROUND + DVec3::X * 1.2, "minecraft:clay");
    filled(&mut a, GROUND, "minecraft:magma");
    let cow = a.adult("minecraft:cow", GROUND + DVec3::Z * 1.2);
    a.world().entity_mut(cow).remove::<ai::MobBrain>();
    a.ticks(5);
    let health = |a: &mut Arena, mob: Entity| {
        let health = a.world().get::<Health>(mob).unwrap();
        health.max - health.current
    };
    assert_eq!(health(&mut a, other), 0.0);
    assert_eq!(health(&mut a, cow), 1.0);

    let player = a.player;
    a.world().get_mut::<Health>(player).unwrap().current = 0.5;
    a.packets();
    a.move_player(GROUND - DVec3::X * 0.9);
    a.ticks(2);
    let message = a.packets().into_iter().find_map(|packet| match packet {
        McpePacketData::DeathInfoPacket(death) => Some(death.death_cause_attack_name.to_string()),
        _ => None,
    });
    assert_eq!(message.as_deref(), Some("death.attack.sulfurCube.hot"));
}

/// `behavior.tempt` and `behavior.pickup_items` steer the hops: a cube comes
/// to a player who holds a block, a small one to a slime ball, and a cube
/// fetches one of the blocks on the ground.
#[test]
fn cubes_hop_to_what_they_want() {
    for (size, item) in [
        (GROWN, "minecraft:andesite"),
        (SMALL, "minecraft:slime_ball"),
    ] {
        let mut a = quiet(12, GameMode::Creative, |_| None);
        let cube = adult_with_variant(&mut a, CUBE, GROUND, size);
        let player = GROUND + DVec3::X * 7.0;
        a.move_player(player);
        a.hold(item, 1);
        wait(&mut a, 400, "a cube beside the player", |a| {
            a.feet(cube).distance(player) < 3.0
        });
    }
    let mut a = quiet(13, GameMode::Creative, |_| None);
    let cube = adult_with_variant(&mut a, CUBE, GROUND, GROWN);
    let stack = world_stack(a.world(), "minecraft:clay", 3).unwrap();
    spawn_item_drop(a.world(), GROUND + DVec3::X * 5.0, stack, None);
    wait(&mut a, 600, "a cube with clay", |a| {
        archetype(a, cube) == "regular"
    });
    assert_eq!(a.take_drops(), [("minecraft:clay".to_owned(), 2)]);
}

/// Slime balls make a small cube grow up.
#[test]
fn slime_balls_grow_a_small_cube() {
    let mut a = quiet(14, GameMode::Creative, |_| None);
    let cube = adult_with_variant(&mut a, CUBE, GROUND, SMALL);
    a.hold("minecraft:slime_ball", 1);
    wait(&mut a, 200, "a grown cube", |a| {
        let feet = a.feet(cube);
        a.move_player(feet - DVec3::X * 1.5);
        a.interact(cube);
        variant(a.world(), cube) == GROWN
    });
    let health = a.world().get::<Health>(cube).unwrap();
    assert_eq!(health.max, 8.0);
}

/// An empty bucket takes a grown cube with its block and puts the same one
/// back; a small one stays out.
#[test]
fn a_bucket_carries_a_grown_cube_with_its_block() {
    let mut a = quiet(15, GameMode::Survival, |_| None);
    a.move_player(BESIDE);
    a.hold("minecraft:bucket", 1);
    let small = adult_with_variant(&mut a, CUBE, GROUND, SMALL);
    a.interact(small);
    assert!(a.world().get_entity(small).is_ok());
    a.world().despawn(small);

    let cube = filled(&mut a, GROUND, "minecraft:white_wool");
    a.interact(cube);
    assert!(a.world().get_entity(cube).is_err());
    let player = a.player;
    let full = a.world().get::<MainInventory>(player).unwrap().0.item(0);
    let full = full.unwrap().clone();
    assert_eq!(full.item_id(), "minecraft:sulfur_cube_bucket");
    let cells = [IVec3::new(2, 63, 0), IVec3::new(2, 64, 0)];
    assert!(fish_bucket::empty(a.world(), player, 0, &full, cells));
    a.ticks(3);
    let cubes = others(&mut a, &[]);
    let [cube] = cubes[..] else {
        panic!("one cube");
    };
    assert_eq!(archetype(&mut a, cube), "light");
    assert_eq!(holds(&mut a, cube).as_deref(), Some("minecraft:white_wool"));
    let left = a.world().get::<MainInventory>(player).unwrap().0.item(0);
    assert_eq!(left.unwrap().item_id(), "minecraft:bucket");
}

/// `type_family`, `spawn_egg_interaction`, `offspring`, `hurt_on_condition`
/// and `experience_reward`.
#[test]
fn a_cube_lives_as_its_definition_says() {
    let mut a = quiet(16, GameMode::Creative, |_| None);
    let cube = adult_with_variant(&mut a, CUBE, GROUND, GROWN);
    for (family, member) in [("sulfur_cube", true), ("animal", true), ("monster", false)] {
        assert_eq!(
            events::is_family(a.world(), cube, family),
            member,
            "{family}"
        );
    }
    a.move_player(BESIDE);
    a.hold("minecraft:sulfur_cube_spawn_egg", 1);
    a.interact(cube);
    let babies = others(&mut a, &[cube]);
    assert_eq!(babies.len(), 1);
    assert_eq!(variant(a.world(), babies[0]), SMALL);
    a.world().despawn(babies[0]);

    a.set_block(IVec3::new(8, 64, 0), "minecraft:lava");
    a.world().get_mut::<Position>(cube).unwrap().0 = DVec3::new(8.5, SURFACE, 0.5);
    a.ticks(2);
    assert!(a.world().get::<Health>(cube).unwrap().current <= 4.0);

    let cube = adult_with_variant(&mut a, CUBE, GROUND, GROWN);
    a.kill_by_player(cube);
    // Out of reach of the orbs.
    a.move_player(FAR);
    a.ticks(40);
    let experience: u32 = a.take_orbs().iter().sum();
    assert!((1..=2).contains(&experience), "{experience}");
}

/// `behavior.slime_keep_on_jumping`, `behavior.slime_random_direction` and
/// `jump.static`: an empty cube hops a block and a quarter high, now this way
/// and now that; without the first goal it stays on the ground, without the
/// second it never turns.
#[test]
fn an_empty_cube_hops_about_by_itself() {
    use crate::entity::mob::components::{HopKeepJumpingGoal, HopRandomDirectionGoal};
    let watch = |a: &mut Arena, cube: Entity, ticks: u32| {
        let mut highest = SURFACE;
        let mut ways = std::collections::BTreeSet::new();
        for _ in 0..ticks {
            a.ticks(1);
            highest = highest.max(a.feet(cube).y);
            let yaw = a.world().get::<Rotation>(cube).unwrap().yaw;
            ways.insert((yaw / 30.0).round() as i32);
        }
        (highest - SURFACE, ways.len())
    };
    let mut a = quiet(20, GameMode::Creative, |_| None);
    let cube = adult_with_variant(&mut a, CUBE, GROUND, GROWN);
    let (rise, ways) = watch(&mut a, cube, 1200);
    assert!((1.2..1.3).contains(&rise), "{rise} high");
    assert!(ways >= 3, "{ways} ways");
    a.world().despawn(cube);

    let cube = adult_with_variant(&mut a, CUBE, GROUND, GROWN);
    a.world().entity_mut(cube).remove::<HopKeepJumpingGoal>();
    assert_eq!(watch(&mut a, cube, 200).0, 0.0);
    a.world().despawn(cube);

    let cube = adult_with_variant(&mut a, CUBE, GROUND, GROWN);
    a.world()
        .entity_mut(cube)
        .remove::<HopRandomDirectionGoal>();
    assert_eq!(watch(&mut a, cube, 400).1, 1);
}

/// `behavior.slime_float`: an empty cube comes up from the floor of a pool, and
/// stays down there without the goal.
#[test]
fn an_empty_cube_comes_up_from_under_water() {
    use crate::entity::mob::components::HopFloatGoal;
    let (stone, water) = (block("minecraft:stone"), block("minecraft:water"));
    for floats in [true, false] {
        let mut a = quiet(21, GameMode::Creative, |pos| match pos.y {
            52 => Some(stone),
            53..=63 => Some(water),
            _ => None,
        });
        let cube = adult_with_variant(&mut a, CUBE, DVec3::new(0.5, 54.0, 0.5), GROWN);
        if !floats {
            a.world().entity_mut(cube).remove::<HopFloatGoal>();
        }
        a.ticks(280);
        let feet = a.feet(cube).y;
        assert_eq!(feet > 61.0, floats, "at {feet}");
    }
}

/// `freezing_immune` and `mob_effect_immunity`: poison and powder snow do
/// nothing to a cube with a block, and do to an empty one.
#[test]
fn a_filled_cube_is_immune_to_poison_and_cold() {
    use crate::entity::components::{ActiveEffect, EffectType, Effects};
    use crate::entity::mob::environment::exposure::Freezing;
    for immune in [true, false] {
        let mut a = quiet(22, GameMode::Creative, |_| None);
        let cube = if immune {
            filled(&mut a, GROUND, "minecraft:clay")
        } else {
            adult_with_variant(&mut a, CUBE, GROUND, GROWN)
        };
        let world = a.world();
        world.entity_mut(cube).remove::<ai::MobBrain>();
        let poison = ActiveEffect::new(0, 200);
        crate::entity::effects::give(world, cube, EffectType::POISON, poison);
        let poisoned = world
            .get::<Effects>(cube)
            .is_some_and(|effects| effects.has(EffectType::POISON));
        assert_eq!(poisoned, !immune);
        for y in 64..=66 {
            a.set_block(IVec3::new(0, y, 0), "minecraft:powder_snow");
        }
        for _ in 0..40 {
            let world = a.world();
            world.get_mut::<Position>(cube).unwrap().0 = GROUND;
            world.get_mut::<Velocity>(cube).unwrap().0 = DVec3::ZERO;
            a.ticks(1);
        }
        let freezes = a.world().get::<Freezing>(cube).is_some();
        assert_eq!(freezes, !immune);
    }
}

/// `timer`: a cube whose block was cut out picks up no other for five seconds.
#[test]
fn a_shorn_cube_waits_before_it_takes_a_block_again() {
    use crate::entity::mob::components::PickupItemsGoal;
    let mut a = quiet(23, GameMode::Survival, |_| None);
    let cube = filled(&mut a, GROUND, "minecraft:clay");
    a.move_player(BESIDE);
    a.hold("minecraft:shears", 1);
    a.interact(cube);
    a.ticks(3);
    assert!(hops(&mut a, cube));
    let seeks = |a: &mut Arena| a.world().get::<PickupItemsGoal>(cube).is_some();
    a.ticks(90);
    assert!(!seeks(&mut a), "too early");
    wait(&mut a, 15, "it looks for blocks", seeks);
}

/// The `none` preset of the mounts: a cube with a block in it does not push a
/// horse a player drives, and does one nobody does.
#[test]
fn a_filled_cube_does_not_push_a_driven_mount() {
    for identifier in ["minecraft:horse", "minecraft:happy_ghast"] {
        let shove = |driven: bool| {
            let mut a = quiet(31, GameMode::Creative, |_| None);
            let at = DVec3::new(0.5, SURFACE, 0.5);
            let mount = a.adult(identifier, at);
            let cube = filled(&mut a, at + DVec3::X * 0.3, "minecraft:stone");
            assert!(a.world().get::<BallPresets>(cube).is_some());
            let steady = a.world().get::<SteadyUnderway>(mount).is_some();
            assert!(steady, "{identifier}");
            if driven {
                a.world()
                    .entity_mut(mount)
                    .insert(Driven { by_view: false });
            }
            for mob in [mount, cube] {
                a.world().get_mut::<Velocity>(mob).unwrap().0 = DVec3::ZERO;
            }
            a.world().run_system_cached(ai::push_mobs).unwrap();
            a.world().get::<Velocity>(mount).unwrap().0.x
        };
        assert!(shove(false) < 0.0, "{identifier} stands like a rock");
        assert_eq!(shove(true), 0.0, "{identifier}");
    }
}
