//! Border blocks and players' own movement (`entity::systems::physics::border`).

use unastar_rules::movement::Controls;

use super::riding::saddled_pig;
use super::*;
use crate::command::Operator;
use crate::entity::components::{PlayerState, Rotation};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::player_life::authority::{MotionTable, PlayerMotion, Situation, WorldTerrain};
use crate::entity::riding::{self, Boarding, Leave, Refusal};
use crate::entity::systems::physics::LayeredBlocks;
use crate::registry::BlockRegistry;
use crate::server::game::item_use::food::chorus_teleport;
use crate::world::chunk::Borders;

/// A row of border blocks 5 below the feet, whose near edge is 3 blocks to the east, and
/// a player that claims to go straight through: how far east of the start it gets.
fn walks_east(ready: impl FnOnce(&mut World, Entity)) -> f64 {
    let border = crate::registry::BlockRegistry::vanilla()
        .default_state_id_by_name("minecraft:border_block")
        .unwrap();
    let mut h = harness(Difficulty::Peaceful);
    let edge = HOME.floor().as_ivec3() + IVec3::X * 3;
    for z in -3..=3 {
        h.set_block(edge + IVec3::new(0, -5, z), border);
    }
    let start = DVec3::new(f64::from(edge.x) - 3.0, HOME.y, HOME.z);
    h.put(start);
    h.idle();
    let player = h.player;
    ready(h.world(), player);
    let mut body = h.world().get::<PlayerMotion>(player).unwrap().body;
    let keys = Controls {
        forward: 1.0,
        yaw: -90.0,
        ..Controls::default()
    };
    let mut farthest = f64::MIN;
    for tick in 1..40 {
        // Its client knows of no wall and hears no correction.
        let input = h.predict(&mut body, &keys, tick);
        h.route(input);
        h.tick();
        farthest = farthest.max(h.feet().x);
    }
    assert!(f64::from(body.feet[0]) > start.x + 5.0, "it claims to");
    farthest - start.x
}

/// As recorded: a survival player stops with its middle 0.3 before the full block, an
/// operator in creative mode walks on. Flight, which the server does not simulate, is no
/// way through.
#[test]
fn a_border_block_stops_players_but_an_operator_in_creative_mode() {
    let mode = |mode: GameMode| {
        move |world: &mut World, player: Entity| {
            *world.get_mut::<GameMode>(player).unwrap() = mode;
        }
    };
    let held = |far: f64, who: &str| assert!((far - 2.7).abs() < 1.0e-3, "{who}: {far}");
    held(walks_east(mode(GameMode::Survival)), "a member");
    held(walks_east(mode(GameMode::Creative)), "in creative mode");
    let survivor = walks_east(|world, player| {
        world.entity_mut(player).insert(Operator);
    });
    held(survivor, "an operator in survival mode");
    let through = walks_east(|world, player| {
        world.entity_mut(player).insert(Operator);
        mode(GameMode::Creative)(world, player);
    });
    assert!(through > 5.0, "{through}");
    let flown = walks_east(|world, player| {
        mode(GameMode::Creative)(world, player);
        world.get_mut::<PlayerState>(player).unwrap().flying = true;
    });
    assert!((2.0..2.701).contains(&flown), "{flown}");
}

/// How far east a piston beside the player gets it, straight or with `slime` before the
/// piston, with a row of border blocks 5 below whose edge is at the player's own block.
fn pushed_east(slime: bool, bordered: bool, ready: impl FnOnce(&mut World, Entity)) -> f64 {
    use crate::registry::block::StateValue;
    use crate::server::game::block_update::support::Face;
    use crate::server::game::blocks::write_block;
    use crate::server::game::redstone::kinds::piston_facing_value;
    let registry = crate::registry::BlockRegistry::vanilla();
    let state = |name: &str| registry.default_state_id_by_name(name).unwrap();
    let mut h = harness(Difficulty::Peaceful);
    let cell = HOME.floor().as_ivec3();
    if bordered {
        for z in -3..=3 {
            let below = cell + IVec3::new(1, -5, z);
            h.set_block(below, state("minecraft:border_block"));
        }
    }
    h.put(HOME);
    h.idle();
    let player = h.player;
    ready(h.world(), player);
    h.idle();
    let mut at = cell - IVec3::X;
    if slime {
        // It does not stick to this, as it would to the floor.
        write_block(h.world(), at - IVec3::Y, state("minecraft:obsidian"), false);
        write_block(h.world(), at, state("minecraft:slime"), false);
        at -= IVec3::X;
    }
    let piston = registry.get_by_name("minecraft:piston").unwrap();
    let facing = StateValue::Int(piston_facing_value(Face::East));
    let piston = piston
        .with_state_value(piston.default_state_id, "facing_direction", facing)
        .unwrap();
    write_block(h.world(), at, piston, false);
    let power = state("minecraft:redstone_block");
    write_block(h.world(), at - IVec3::X, power, false);
    let mut farthest = f64::MIN;
    for _ in 0..40 {
        h.idle();
        farthest = farthest.max(h.feet().x);
    }
    farthest - f64::from(cell.x)
}

/// A piston moves the server's copy of a player, slime throws it: neither gets one over a
/// border block, whom it lets through is pushed on.
#[test]
fn a_piston_gets_no_player_over_a_border_block() {
    let member = |_: &mut World, _: Entity| {};
    let operator = |world: &mut World, player: Entity| {
        world.entity_mut(player).insert(Operator);
        *world.get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
    };
    for slime in [false, true] {
        let free = pushed_east(slime, false, member);
        assert!(free > 1.0, "slime {slime}: pushed to {free}");
        let held = pushed_east(slime, true, member);
        assert!((0.5..0.701).contains(&held), "slime {slime}: {held}");
        let through = pushed_east(slime, true, operator);
        assert!(through > 1.0, "slime {slime}: {through}");
    }
}

/// Stone below y 64 everywhere, and a wall of border blocks along z in the columns at x.
struct Field {
    x: i32,
    columns: Borders,
}

impl Field {
    fn new(x: i32) -> Self {
        let columns = [1 << (x & 15); 16];
        Self { x, columns }
    }
}

impl BlockSource for Field {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        Some(if pos.y < 64 {
            *blocks::STONE
        } else {
            *blocks::AIR
        })
    }

    fn registry(&self) -> &BlockRegistry {
        BlockRegistry::vanilla()
    }

    fn borders(&self, chunk: (i32, i32)) -> Option<&Borders> {
        (chunk.0 == self.x >> 4).then_some(&self.columns)
    }
}

impl LayeredBlocks for Field {
    fn second_layer_at(&self, _: IVec3) -> Option<u32> {
        Some(*blocks::AIR)
    }
}

/// Near the middle of the world and where 32 bits hold a place by 0.002 and by 0.008.
const FAR: [i32; 6] = [6, 1_000, -500, 16_390, -20_000, 70_000];

/// How deep a player may seem to be in the wall at `x`: a few steps of such a number.
fn rounding(x: i32) -> f64 {
    (5.0 * f64::from(x).abs() * f64::from(f32::EPSILON)).max(2.0e-4)
}

/// However far out a walker is held at the edge, as if its client saw no wall.
#[test]
fn a_border_block_holds_a_walker_anywhere() {
    let table = MotionTable::new(BlockRegistry::vanilla());
    for x in FAR {
        let field = Field::new(x);
        let terrain = WorldTerrain {
            blocks: &field,
            table: &table,
        };
        let start = DVec3::new(f64::from(x) - 2.5, 64.0, 0.5);
        let mut motion = PlayerMotion::spawned(eyes(start));
        let mut client = motion.body;
        let keys = Controls {
            forward: 1.0,
            yaw: -90.0,
            ..Controls::default()
        };
        for tick in 1..200 {
            let changes = unastar_rules::movement::step(&mut client, &keys, &terrain);
            let input = Harness::reports(&client, &keys, &changes, tick);
            motion.input(&input, &terrain, &Situation::default());
            let deep = f64::from(motion.body.feet[0]) + 0.3 - f64::from(x);
            assert!(deep <= rounding(x), "{x}, input {tick}: {deep} deep");
            if tick > 40 {
                assert!(deep > -0.05, "{x}, input {tick}: {deep}, it gets there");
            }
        }
        assert!(
            f64::from(client.feet[0]) > f64::from(x) + 5.0,
            "it claims to"
        );
    }
}

/// A client that flies in creative mode gets into the wall by no step, however small, nor
/// over it from as deep as it got; back it does.
#[test]
fn nobody_creeps_through_a_border_block_in_flight() {
    let table = MotionTable::new(BlockRegistry::vanilla());
    let flying = Situation {
        flight: true,
        ..Situation::default()
    };
    for x in FAR {
        let field = Field::new(x);
        let terrain = WorldTerrain {
            blocks: &field,
            table: &table,
        };
        let edge = f64::from(x) - 0.3;
        for step in [3.0e-5, 9.0e-4, 0.01, 0.09, 0.7, 5.0] {
            let mut motion = PlayerMotion::spawned(eyes(DVec3::new(edge, 80.0, 0.5)));
            let mut tick = 0;
            let mut claims = |motion: &mut PlayerMotion, by: f32| {
                let mut client = motion.body;
                let to = client.feet[0] + by;
                // As small a step as there is so far out.
                client.feet[0] = if to == client.feet[0] {
                    to.next_up()
                } else {
                    to
                };
                tick += 1;
                let input = Harness::reports(
                    &client,
                    &Controls::default(),
                    &unastar_rules::movement::Changes::default(),
                    tick,
                );
                motion.input(&input, &terrain, &flying);
                f64::from(motion.body.feet[0]) - edge
            };
            for _ in 0..300 {
                let deep = claims(&mut motion, step);
                assert!(deep <= rounding(x), "{x}, by {step}: {deep} deep");
            }
            for by in [0.05, 1.2, 3.0] {
                let deep = claims(&mut motion, by);
                assert!(deep <= rounding(x), "{x}, by {step}, then {by}: {deep}");
            }
            // On foot it is held as well.
            let mut client = motion.body;
            let keys = Controls {
                forward: 1.0,
                yaw: -90.0,
                ..Controls::default()
            };
            let mut walker = motion.clone();
            for tick in 1000..1040 {
                let changes = unastar_rules::movement::step(&mut client, &keys, &terrain);
                let input = Harness::reports(&client, &keys, &changes, tick);
                walker.input(&input, &terrain, &Situation::default());
            }
            let deep = f64::from(walker.body.feet[0]) - edge;
            assert!(deep <= rounding(x), "{x}, by {step}, on foot: {deep}");

            assert!(claims(&mut motion, -2.0) < -1.9, "{x}: it can go back");
            motion.crosses_borders = true;
            assert!(claims(&mut motion, 6.0) > 3.0, "{x}: who may cross does");
        }
    }
}

/// Border blocks under the platform in the columns at `x`, all along what is loaded near.
fn wall_at(h: &mut Harness, x: i32) {
    let border = BlockRegistry::vanilla()
        .default_state_id_by_name("minecraft:border_block")
        .unwrap();
    for z in -8..=18 {
        h.set_block(IVec3::new(x, HOME.y as i32 - 5, z), border);
    }
}

fn becomes_operator(h: &mut Harness) {
    let player = h.player;
    let world = h.world();
    world.entity_mut(player).insert(Operator);
    *world.get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
}

/// Nobody gets off `ride` over the border block beside it, whichever way it faces, nor is
/// saved there; an operator in creative mode does.
fn gets_off_on_its_side(ride: impl Fn(&mut Harness, DVec3) -> Entity, half: f64) {
    for (wall, side) in [(1, 1.0), (4, -1.0)] {
        // Right at the wall, which is west of it, then east.
        let edge = f64::from(if side > 0.0 { wall + 1 } else { wall });
        let feet = DVec3::new(edge + side * (half + 0.01), GROUND, HOME.z);
        let mut over = 0;
        for operator in [false, true] {
            let mut h = harness(Difficulty::Peaceful);
            wall_at(&mut h, wall);
            if operator {
                becomes_operator(&mut h);
            }
            let player = h.player;
            let mount = ride(&mut h, feet);
            for yaw in [0.0, 90.0, 180.0, -90.0] {
                let world = h.world();
                world.get_mut::<Position>(mount).unwrap().0 = feet;
                world.get_mut::<Rotation>(mount).unwrap().yaw = yaw;
                riding::mount(world, player, mount, Boarding::Placed).unwrap();
                let saved = riding::saved_eye(world, player).unwrap();
                assert!(riding::dismount(world, player, Leave::Asked));
                let stands = world.get::<Position>(player).unwrap().0;
                for at in [saved, stands] {
                    let from_wall = (at.x - edge) * side;
                    if operator {
                        over += usize::from(from_wall < 0.0);
                    } else {
                        assert!(from_wall >= 0.3 - 1.0e-6, "{wall}, {yaw}: at {at}");
                    }
                }
            }
        }
        assert!(over >= 2, "{wall}: an operator gets off there");
    }
}

fn vehicle(h: &mut Harness, identifier: &str, feet: DVec3) -> Entity {
    let vehicle = spawn_mob(h.world(), identifier, feet, 0.0, SpawnCause::Spawned).unwrap();
    apply_pending_definitions(h.world());
    vehicle
}

#[test]
fn nobody_gets_off_a_boat_over_a_border_block() {
    gets_off_on_its_side(|h, feet| vehicle(h, "minecraft:boat", feet), 0.7);
}

#[test]
fn nobody_gets_off_a_minecart_over_a_border_block() {
    gets_off_on_its_side(|h, feet| vehicle(h, "minecraft:minecart", feet), 0.49);
}

#[test]
fn nobody_gets_off_a_pig_over_a_border_block() {
    gets_off_on_its_side(saddled_pig, 0.45);
}

/// Nor gets on what stands beyond one, which would be the same way over.
#[test]
fn nobody_mounts_over_a_border_block() {
    let mut h = harness(Difficulty::Peaceful);
    let player = h.player;
    let boat = vehicle(&mut h, "minecraft:boat", HOME - DVec3::X * 2.2);
    assert_eq!(riding::can_ride(h.world(), player, boat), Ok(()));
    wall_at(&mut h, 3);
    let mounted = riding::mount(h.world(), player, boat, Boarding::Asked);
    assert_eq!(mounted, Err(Refusal::WalledOff));
    becomes_operator(&mut h);
    assert_eq!(riding::can_ride(h.world(), player, boat), Ok(()));
}

/// A chorus fruit takes nobody over one.
#[test]
fn a_chorus_fruit_takes_nobody_over_a_border_block() {
    // The row is longer than the fruit reaches.
    let farthest = |walled: bool, operator: bool| {
        let mut h = harness(Difficulty::Peaceful);
        if walled {
            wall_at(&mut h, 6);
        }
        if operator {
            becomes_operator(&mut h);
        }
        let player = h.player;
        let mut farthest = f64::MIN;
        for _ in 0..80 {
            h.put(HOME);
            chorus_teleport(h.world(), player, [8.0; 3]);
            farthest = farthest.max(h.feet().x);
        }
        farthest
    };
    assert!(farthest(false, false) > 7.0);
    let held = farthest(true, false);
    assert!(HOME.x < held && held < 6.0, "{held}");
    assert!(farthest(true, true) > 7.0);
}
