//! The filled sulfur cubes of BDS 1.26.71 (`docs/research/animals-bds-1.26.71`),
//! one of every kind of block: dropped, rolling over grass and ice, in flight,
//! against a wall and before a player who walks or sprints into them. Each is
//! started here as BDS's was and has to go the same way, tick by tick.

use std::collections::BTreeMap;

use glam::{DVec3, IVec3};
use serde::Deserialize;

use super::facets::{Arena, SURFACE, block};
use super::sulfur_cube::{BLOCKS, filled, hit_from_the_west, quiet};
use crate::entity::components::{GameMode, OnGround, PlayerInput, Position, Velocity};

/// Where a cube was, tick by tick, on the axes that matter.
#[derive(Deserialize)]
struct Way {
    #[serde(default)]
    x: Vec<f64>,
    #[serde(default)]
    y: Vec<f64>,
    /// Where the player was who walked along x into it.
    #[serde(default)]
    player: Vec<f64>,
}

impl Way {
    fn at(&self, tick: usize) -> DVec3 {
        let on = |axis: &[f64]| axis.get(tick).copied().unwrap_or(0.0);
        DVec3::new(on(&self.x), on(&self.y), 0.0)
    }

    /// The ticks up to the wall of BDS's arena, 32 blocks across, or to where its
    /// player brakes (BDS pushes with the speed of two ticks before then).
    fn undisturbed(&self) -> usize {
        let ticks = self.x.len().max(self.y.len());
        let wall = self.x.iter().position(|x| *x > ARENA_END);
        let steps: Vec<f64> = self.player.windows(2).map(|at| at[1] - at[0]).collect();
        let brakes = steps.windows(2).position(|step| step[1] < step[0] - 0.01);
        wall.unwrap_or(ticks).min(brakes.map_or(ticks, |at| at + 2))
    }
}

fn ways(scene: &str) -> BTreeMap<String, Way> {
    let mut table: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/bds-1.26.71-cubes.json")).unwrap();
    let ways: BTreeMap<String, Way> = serde_json::from_value(table[scene].take()).unwrap();
    assert_eq!(ways.len(), BLOCKS.len(), "{scene}: a cube of every kind");
    ways
}

/// How far east a cube gets in 32 blocks.
const ARENA_END: f64 = 31.4;

/// BDS's places are written to four decimals, so a step is off by up to 1e-4;
/// what the way adds up to may be off by this much.
const CLOSE: f64 = 0.02;

/// Every cube of `scene` started where and as fast as BDS's: the largest gap
/// between the two ways, by kind.
fn replay(scene: &str, build: impl Fn(IVec3) -> Option<u32>) {
    let mut a = quiet(40, GameMode::Survival, build);
    let mut off = Vec::new();
    for (kind, way) in ways(scene) {
        let item = BLOCKS.iter().find(|(name, _)| *name == kind).unwrap().1;
        let from = way.at(0);
        // BDS's cubes went east from wherever they stood.
        let start = DVec3::new(0.5, SURFACE + from.y, 0.5);
        let cube = filled(&mut a, start.with_y(SURFACE), item);
        // It lies on the ground.
        a.ticks(2);
        let world = a.world();
        world.get_mut::<Position>(cube).unwrap().0 = start;
        let resting = world.get::<Velocity>(cube).unwrap().0.y;
        let mut motion = way.at(1) - from;
        if from.y == 0.0 && motion.y == 0.0 {
            motion.y = resting;
        }
        world.get_mut::<Velocity>(cube).unwrap().0 = motion;
        world.get_mut::<OnGround>(cube).unwrap().0 = from.y == 0.0;
        let mut worst = (0.0, 0);
        for tick in 1..way.undisturbed() {
            step(&mut a, &way, tick, start.x - from.x);
            let gap = (a.feet(cube) - start - (way.at(tick) - from)).length();
            if gap > worst.0 {
                worst = (gap, tick);
            }
        }
        if worst.0 > CLOSE {
            off.push(format!("{kind}: {:.3} off at tick {}", worst.0, worst.1));
        }
        a.world().despawn(cube);
    }
    assert!(off.is_empty(), "{scene}: {off:?}");
}

/// One tick, with the player where BDS's was before it.
fn step(a: &mut Arena, way: &Way, tick: usize, east: f64) {
    if let [before, now] = way.player.get(tick - 1..=tick).unwrap_or_default() {
        a.move_player(DVec3::new(before + east, SURFACE, 0.5));
        let velocity = DVec3::X * (now - before);
        let player = a.player;
        a.world().entity_mut(player).insert(PlayerInput {
            velocity,
            ..PlayerInput::default()
        });
    }
    a.ticks(1);
}

/// `bounciness` and `air_drag_modifier`: from six blocks up, every bounce of 90
/// ticks. A cube comes off the ground with its share of the speed, less the
/// pull of what was left of the tick.
#[test]
fn cubes_drop_and_bounce_as_on_bds() {
    replay("drop", |_| None);
}

/// `friction_modifier`: over grass and over packed ice.
#[test]
fn cubes_roll_as_on_bds() {
    replay("roll", |_| None);
    let ice = block("minecraft:packed_ice");
    replay("roll ice", |pos| {
        (pos.y == SURFACE as i32 - 1).then_some(ice)
    });
}

/// `air_drag_modifier` on all three axes, and the bounces of a slanting fall.
#[test]
fn cubes_fly_as_on_bds() {
    replay("fly", |_| None);
}

/// `bounciness` sideways: however slow, a cube comes back off a wall.
#[test]
fn cubes_come_off_a_wall_as_on_bds() {
    let stone = block("minecraft:stone");
    // BDS's wall began 4.5 blocks east of where the cube stood.
    replay("wall", |pos| {
        (pos.x >= 5 && (SURFACE as i32..SURFACE as i32 + 4).contains(&pos.y)).then_some(stone)
    });
}

/// `pushable_by_entity`: a player walks (0.216 a tick) and sprints (0.281) into
/// the cube and on behind it, 40 ticks long.
#[test]
fn a_player_pushes_cubes_as_on_bds() {
    replay("kick walk", |_| None);
    replay("kick sprint", |_| None);
}

/// `knockback_resistance` and the player's `apply_knockback_rules`: a fist sends
/// a cube two blocks off away as fast as BDS's went in its first tick, whichever
/// block it holds. BDS's player looked at its foot, 39 degrees down.
#[test]
fn a_fist_launches_cubes_as_on_bds() {
    let mut a = quiet(41, GameMode::Survival, |_| None);
    let mut off = Vec::new();
    for (kind, way) in ways("hit") {
        let item = BLOCKS.iter().find(|(name, _)| *name == kind).unwrap().1;
        let cube = filled(&mut a, DVec3::new(0.5, SURFACE, 0.5), item);
        a.ticks(2);
        let resting = a.world().get::<Velocity>(cube).unwrap().0;
        let before = a.feet(cube);
        let launched = hit_from_the_west(&mut a, cube, "", 39.0);
        // The hit adds to how a cube lies there, which the helper takes away.
        a.world().get_mut::<Velocity>(cube).unwrap().0 = launched + resting;
        a.ticks(1);
        let went = a.feet(cube) - before;
        let bds = way.at(1) - way.at(0);
        if (went - bds).length() > 0.01 {
            off.push(format!("{kind}: {went}, BDS {bds}"));
        }
        a.world().despawn(cube);
        a.ticks(12);
    }
    assert!(off.is_empty(), "{off:#?}");
}
