//! A mob's body and the player's simulation (`unastar_rules::movement`,
//! bit for bit BDS 1.26.51's in these blocks) moved side by side through the
//! same blocks: they must hold, carry and slow both alike.

use glam::{DVec3, IVec3};
use unastar_rules::movement::{self, Controls};

use super::super::tests::TestBlocks;
use super::super::{LivingStep, step_living};
use super::*;
use crate::entity::components::FallDistance;
use crate::entity::player_life::authority::{MotionTable, WorldTerrain};
use crate::registry::BlockRegistry;

/// A mob as wide and tall as the player, that climbs as the player does.
fn mob() -> PhysicsBody {
    PhysicsBody {
        blocks: BlockTraits {
            climbs: true,
            ..BlockTraits::NONE
        },
        ..PhysicsBody::living(0.6, 1.8)
    }
}

/// A mob's body stepped as `tick_physics` steps it.
struct Mob {
    body: PhysicsBody,
    feet: DVec3,
    velocity: DVec3,
    on_ground: bool,
    fall: FallDistance,
}

impl Mob {
    fn at(body: PhysicsBody, feet: DVec3) -> Self {
        Self {
            body,
            feet,
            velocity: DVec3::ZERO,
            on_ground: false,
            fall: FallDistance::default(),
        }
    }

    fn step(&mut self, blocks: &TestBlocks) -> BlockContact {
        let moved = step_living(
            blocks,
            &self.body,
            self.feet,
            &mut self.velocity,
            &mut self.on_ground,
            0,
            LivingStep {
                fallen: self.fall.distance,
                boxes: &mut Vec::new(),
                effects: Default::default(),
                swimming: false,
                climbing: None,
            },
        );
        self.fall = self
            .fall
            .after_move(moved.feet.y - self.feet.y, self.on_ground, moved.liquid);
        if moved.contact.breaks_fall(&self.body.blocks) {
            self.fall = FallDistance::default();
        }
        self.feet = moved.feet;
        moved.contact
    }
}

/// Stone at y = 63 with `fill` above it from y = 64 up to `top`, in the
/// columns x and z -1..=1.
fn pit(fill: &str, top: i32) -> TestBlocks {
    let mut blocks = TestBlocks::floor("minecraft:stone", 63);
    for x in -1..=1 {
        for z in -1..=1 {
            for y in 64..=top {
                blocks.set(IVec3::new(x, y, z), fill);
            }
        }
    }
    blocks
}

/// The most the heights of a mob and a player may differ after one tick that
/// began at the same height: under three `f32` steps between y 64 and 128.
const ROUNDING: f64 = 2.0e-5;

/// Move a mob and a player from `feet` at `velocity` for `ticks` ticks and
/// check that they are at the same place after each.
///
/// BDS carries a player's box from move to move in `f32`
/// (`docs/quirks/bds.md`, player movement rounding), so its height rounds the
/// same way tick after tick on the way down vines or a honey wall, some 0.0001
/// in 40 ticks; our mobs move in `f64`. Each tick is therefore compared by
/// itself: the mob goes on from the player's height, with its own velocity.
fn move_alike(blocks: &TestBlocks, feet: DVec3, velocity: DVec3, on_ground: bool, ticks: u32) {
    let table = MotionTable::new(BlockRegistry::vanilla());
    let terrain = WorldTerrain {
        blocks,
        table: &table,
    };
    let mut player = movement::Body::at(feet.as_vec3().to_array());
    player.velocity = velocity.as_vec3().to_array();
    player.on_ground = on_ground;
    let mut mob = Mob::at(mob(), feet);
    mob.velocity = velocity;
    mob.on_ground = on_ground;
    for tick in 0..ticks {
        movement::step(&mut player, &Controls::default(), &terrain);
        mob.step(blocks);
        let theirs = glam::Vec3::from_array(player.feet).as_dvec3();
        let off = (mob.feet - theirs).abs();
        assert!(
            off.y < ROUNDING && off.x.max(off.z) < 1.0e-4,
            "tick {tick}: the mob is at {}, the player at {theirs}",
            mob.feet
        );
        mob.feet.y = theirs.y;
    }
    assert_ne!(mob.feet, feet, "nothing moved");
}

#[test]
fn a_mob_sinks_through_the_blocks_that_hold_it_as_a_player_does() {
    for block in [
        "minecraft:web",
        "minecraft:sweet_berry_bush",
        "minecraft:powder_snow",
    ] {
        // A short fall sinks in at once.
        move_alike(
            &pit(block, 65),
            DVec3::new(0.5, 67.0, 0.5),
            DVec3::ZERO,
            false,
            40,
        );
    }
}

/// A fall of more than 2.5 blocks ends on top of powder snow for a tick.
#[test]
fn a_long_fall_lands_on_powder_snow_before_it_sinks_in() {
    let blocks = pit("minecraft:powder_snow", 65);
    move_alike(&blocks, DVec3::new(0.5, 71.0, 0.5), DVec3::ZERO, false, 60);
    let mut mob = Mob::at(mob(), DVec3::new(0.5, 71.0, 0.5));
    let mut landed = Vec::new();
    for _ in 0..60 {
        mob.step(&blocks);
        if mob.on_ground {
            landed.push(mob.feet.y);
        }
    }
    assert!((landed[0] - 65.9).abs() < 1.0e-9, "landed at {landed:?}");
    assert!((mob.feet.y - 64.0).abs() < 1.0e-9, "then sank to the floor");
}

#[test]
fn a_climbing_mob_slides_down_vines_as_a_player_does() {
    move_alike(
        &pit("minecraft:vine", 74),
        DVec3::new(0.5, 73.5, 0.5),
        DVec3::ZERO,
        false,
        40,
    );
    // Without `minecraft:can_climb` it falls.
    let mut mob = Mob::at(PhysicsBody::living(0.6, 1.8), DVec3::new(0.5, 73.5, 0.5));
    for _ in 0..10 {
        mob.step(&pit("minecraft:vine", 74));
    }
    assert!(mob.feet.y < 70.5, "held at {}", mob.feet.y);
}

/// Walking against a wall in vines climbs it at 0.2 a tick, as the player
/// holding the forward key does; a mob without `minecraft:can_climb` stays
/// down.
#[test]
fn a_mob_pushing_against_a_wall_climbs_its_vines_as_a_player_does() {
    let mut blocks = TestBlocks::floor("minecraft:stone", 63);
    for y in 64..=68 {
        blocks.set(IVec3::new(0, y, 0), "minecraft:vine");
        blocks.set(IVec3::new(0, y, 1), "minecraft:stone");
    }
    let table = MotionTable::new(BlockRegistry::vanilla());
    let terrain = WorldTerrain {
        blocks: &blocks,
        table: &table,
    };
    let feet = DVec3::new(0.5, 64.0, 0.7);
    let forward = Controls {
        forward: 1.0,
        ..Controls::default()
    };
    let mut player = movement::Body::at(feet.as_vec3().to_array());
    player.on_ground = true;
    let mut climber = Mob::at(mob(), feet);
    let mut walker = Mob::at(PhysicsBody::living(0.6, 1.8), feet);
    climber.on_ground = true;
    walker.on_ground = true;
    for tick in 0..20 {
        movement::step(&mut player, &forward, &terrain);
        for mob in [&mut climber, &mut walker] {
            mob.velocity.z = 0.1;
            mob.step(&blocks);
        }
        assert!(
            (climber.feet.y - f64::from(player.feet[1])).abs() < 1.0e-4,
            "tick {tick}: {} vs the player's {}",
            climber.feet.y,
            player.feet[1]
        );
    }
    assert!(climber.feet.y > 67.0, "climbed to {}", climber.feet.y);
    assert_eq!(walker.feet.y, 64.0);
}

#[test]
fn slime_honey_and_a_honey_side_slow_a_mob_as_a_player() {
    for block in ["minecraft:slime", "minecraft:honey_block"] {
        move_alike(
            &TestBlocks::floor(block, 63),
            DVec3::new(0.5, 64.0, 0.5),
            DVec3::new(0.3, -0.0784, 0.0),
            true,
            12,
        );
    }
    // Falling along the side of a honey wall, its box in the wall's cells.
    let mut wall = TestBlocks::floor("minecraft:stone", 63);
    for y in 64..=80 {
        for z in -1..=1 {
            wall.set(IVec3::new(1, y, z), "minecraft:honey_block");
        }
    }
    move_alike(
        &wall,
        DVec3::new(0.75, 78.0, 0.5),
        DVec3::new(0.0, 0.0, 0.05),
        false,
        40,
    );
}

/// `minecraft:block_movement_slowdown_immunity` lets a body through the
/// blocks it names and no others.
#[test]
fn an_immune_mob_falls_through_the_blocks_it_names_only() {
    let mut immune = mob();
    immune.blocks.slowdown_immunity.insert(BlockKind::Cobweb);
    for (block, falls) in [
        ("minecraft:web", true),
        ("minecraft:sweet_berry_bush", false),
    ] {
        let blocks = pit(block, 73);
        let mut mob = Mob::at(immune, DVec3::new(0.5, 73.0, 0.5));
        for _ in 0..12 {
            mob.step(&blocks);
        }
        assert_eq!(mob.feet.y < 69.0, falls, "{block}: at {}", mob.feet.y);
    }
}

/// Scaffolding carries every body on its top and lets one inside through;
/// powder snow carries one with `minecraft:can_stand_on_powder_snow`.
#[test]
fn scaffolding_and_powder_snow_carry_the_bodies_that_stand_on_them() {
    let mut light = mob();
    light.blocks.stands_on_powder_snow = true;
    for (block, body, stands) in [
        ("minecraft:scaffolding", mob(), true),
        ("minecraft:powder_snow", light, true),
        ("minecraft:powder_snow", mob(), false),
    ] {
        let blocks = pit(block, 65);
        let mut mob = Mob::at(body, DVec3::new(0.5, 66.5, 0.5));
        for _ in 0..60 {
            mob.step(&blocks);
        }
        assert!(mob.on_ground, "{block}");
        let height = if stands { 66.0 } else { 64.0 };
        assert!(
            (mob.feet.y - height).abs() < 1.0e-9,
            "{block}: {}",
            mob.feet
        );
    }
    // From inside, a jump passes the top and lands on it.
    let blocks = pit("minecraft:scaffolding", 64);
    let mut mob = Mob::at(mob(), DVec3::new(0.5, 64.0, 0.5));
    mob.velocity.y = 0.42;
    for _ in 0..30 {
        mob.step(&blocks);
    }
    assert!((mob.feet.y - 65.0).abs() < 1.0e-9, "at {}", mob.feet);
}

/// Only a grown bush has thorns, and only a body moving across it is
/// pricked.
#[test]
fn a_grown_sweet_berry_bush_pricks_a_moving_body() {
    let entry = BlockRegistry::vanilla()
        .get_by_name("minecraft:sweet_berry_bush")
        .unwrap();
    for (growth, speed, pricked) in [(0, 0.1, false), (2, 0.1, true), (2, 0.0, false)] {
        let state = entry
            .with_state_value(entry.default_state_id, "growth", StateValue::Int(growth))
            .unwrap();
        let mut blocks = TestBlocks::floor("minecraft:stone", 63);
        blocks.set_state(IVec3::new(0, 64, 0), state);
        let mut mob = Mob::at(mob(), DVec3::new(0.5, 64.0, 0.5));
        mob.velocity.x = speed;
        let contact = mob.step(&blocks);
        assert!(contact.sweet_berry_bush);
        assert_eq!(contact.pricked, pricked, "growth {growth}, speed {speed}");
    }
}

/// Soul sand grips less and honey lowers a jump, unless the mob is immune.
#[test]
fn soul_sand_grips_less_and_honey_lowers_a_jump() {
    let feet = DVec3::new(0.5, 63.875, 0.5);
    let blocks = TestBlocks::floor("minecraft:soul_sand", 63);
    let plain = living_block_friction(&blocks, feet);
    assert!(acceleration_friction(&blocks, &mob(), feet) > plain);
    let mut immune = mob();
    immune.blocks.slowdown_immunity.insert(BlockKind::SoulSand);
    assert_eq!(acceleration_friction(&blocks, &immune, feet), plain);
    let feet = DVec3::new(0.5, 64.0, 0.5);
    let scale = |block| jump_scale(&TestBlocks::floor(block, 63), feet);
    assert_eq!(scale("minecraft:honey_block"), HONEY_JUMP);
    assert_eq!(scale("minecraft:slime"), 1.0);
}

/// A mob that falls onto slime goes back up nearly as fast as it came, lower
/// each time, and comes to rest.
#[test]
fn a_mob_bounces_on_slime() {
    let mut blocks = TestBlocks::floor("minecraft:stone", 62);
    for x in -1..=1 {
        for z in -1..=1 {
            blocks.set(IVec3::new(x, 63, z), "minecraft:slime");
        }
    }
    let mut mob = Mob::at(mob(), DVec3::new(0.5, 67.0, 0.5));
    let (mut falling, mut heights) = (true, Vec::new());
    for _ in 0..600 {
        mob.step(&blocks);
        if falling && mob.velocity.y > 0.0 {
            falling = false;
        } else if !falling && mob.velocity.y <= 0.0 {
            falling = true;
            heights.push(mob.feet.y - 64.0);
        }
    }
    assert!(heights.len() > 2, "{heights:?}");
    assert!(heights[0] > 1.5 && heights[0] < 3.0, "{heights:?}");
    assert!(heights.is_sorted_by(|a, b| a >= b), "{heights:?}");
    assert!(mob.velocity.y.abs() < 0.2 && mob.feet.y < 64.2);
}

/// An item sinks slowly through cobwebs, and slides less far on honey than on
/// stone.
#[test]
fn items_hang_in_cobwebs_and_stick_to_honey() {
    use super::super::step_body;
    let body = PhysicsBody::ITEM;
    let run = |blocks: &TestBlocks, start: DVec3, push: DVec3, ticks: u64| {
        let (mut velocity, mut on_ground, mut feet) = (push, false, start);
        for age in 0..ticks {
            feet = step_body(blocks, &body, feet, &mut velocity, &mut on_ground, age);
        }
        feet
    };
    let above = DVec3::new(0.5, 67.5, 0.5);
    let web = run(&pit("minecraft:web", 68), above, DVec3::ZERO, 20);
    let air = run(&pit("minecraft:air", 68), above, DVec3::ZERO, 20);
    assert!(above.y - web.y < 0.2 && above.y - web.y > 0.0, "{web}");
    assert!(above.y - air.y > 3.0, "{air}");

    let slide = |floor: &str| {
        let blocks = TestBlocks::floor(floor, 63);
        let start = DVec3::new(0.5, 64.0, 0.5);
        run(&blocks, start, DVec3::X * 0.3, 40).x - start.x
    };
    let (honey, stone) = (slide("minecraft:honey_block"), slide("minecraft:stone"));
    assert!(honey > 0.0 && honey < stone * 0.8, "{honey} {stone}");
}
