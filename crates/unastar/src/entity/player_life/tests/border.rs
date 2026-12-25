//! Border blocks and players' own movement (`entity::systems::physics::border`).

use unastar_rules::movement::Controls;

use super::*;
use crate::command::Operator;
use crate::entity::components::PlayerState;
use crate::entity::player_life::authority::PlayerMotion;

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
