//! Parts of a circuit whose power comes from something else in the running
//! server: targets, trapped chests, daylight, plates under other actors, and
//! what a player does to tripwire and unstable TNT.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use serde_json::json;
use unastar_data::actor_identifiers::ActorType;
use unastar_data::game_rules::GameRuleValue;

use crate::ecs::events::ServerEvent;
use crate::entity::components::{ContainerWindows, DroppedItem, Position};
use crate::entity::mob::{MobKind, SpawnCause, spawn_mob};
use crate::entity::projectile::launch_dispensed;
use crate::entity::systems::BlockSource;
use crate::item::ItemStack;
use crate::item::test_support::stack;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::block_update::tests::state;
use crate::server::game::blocks::{commit_block_event, set_block, write_block};
use crate::server::game::capture_replay::Replay;
use crate::world::chunk::blocks::STONE;
use crate::world::rules::{GameRules, WorldTime};

const CELL: IVec3 = IVec3::new(3, -60, 1);

fn server() -> Replay {
    let mut h = Replay::new();
    h.world()
        .resource_mut::<GameRules>()
        .set_value("randomtickspeed", GameRuleValue::Int(0))
        .expect("randomtickspeed is a game rule");
    h
}

fn plain(block: &str) -> u32 {
    state(block, &json!({}))
}

fn ticks(h: &mut Replay, count: usize) {
    for _ in 0..count {
        h.tick();
    }
}

fn is(h: &mut Replay, pos: IVec3, block: &str) -> bool {
    let state = h.world().block_at(pos).expect("a loaded column");
    BlockRegistry::vanilla()
        .get_by_runtime_id(state)
        .unwrap()
        .string_id
        == block
}

fn value(h: &mut Replay, pos: IVec3, property: &str) -> StateValue {
    let state = h.world().block_at(pos).expect("a loaded column");
    BlockRegistry::vanilla()
        .get_by_runtime_id(state)
        .unwrap()
        .state_value(state, property)
        .expect(property)
}

const LIT: &str = "minecraft:lit_redstone_lamp";

/// Tick until the lamp at `pos` is `lit` or not, at most `most` ticks.
fn lamp_turns(h: &mut Replay, pos: IVec3, lit: bool, most: usize) -> bool {
    for _ in 0..most {
        if is(h, pos, LIT) == lit {
            return true;
        }
        h.tick();
    }
    false
}

fn broken_by_player(h: &mut Replay, pos: IVec3) {
    let block_id = h.world().block_at(pos).unwrap();
    let broken = ServerEvent::BlockBreak {
        entity: h.player,
        player_id: String::new(),
        position: pos.into(),
        block_id,
    };
    commit_block_event(h.world(), &broken);
}

/// A snowball that hits a target lights the lamp beside it for a moment.
#[test]
fn a_target_gives_power_when_it_is_hit() {
    let mut h = server();
    let lamp = CELL + IVec3::Z;
    set_block(h.world(), CELL, plain("minecraft:target"), false);
    set_block(h.world(), lamp, plain("minecraft:redstone_lamp"), false);
    ticks(&mut h, 4);
    assert!(!is(&mut h, lamp, LIT));
    let start = CELL.as_dvec3() + DVec3::new(-1.5, 0.4, 0.5);
    launch_dispensed(h.world(), &stack("minecraft:snowball", 1), start, DVec3::X)
        .expect("a snowball")
        .expect("dispensers throw snowballs");
    assert!(lamp_turns(&mut h, lamp, true, 12));
    assert!(lamp_turns(&mut h, lamp, false, 24));
}

/// A trapped chest gives power while a player looks into it.
#[test]
fn a_trapped_chest_gives_power_while_it_is_open() {
    let mut h = server();
    let lamp = CELL + IVec3::Z;
    set_block(h.world(), CELL, plain("minecraft:trapped_chest"), false);
    set_block(h.world(), lamp, plain("minecraft:redstone_lamp"), false);
    ticks(&mut h, 4);
    let player = h.player;
    assert!(crate::server::game::containers::open(
        h.world(),
        player,
        CELL
    ));
    assert!(lamp_turns(&mut h, lamp, true, 8));
    ticks(&mut h, 10);
    assert!(is(&mut h, lamp, LIT), "it stays open");
    let mut windows = h.world().get_mut::<ContainerWindows>(player).unwrap();
    assert!(windows.close().is_some());
    assert!(lamp_turns(&mut h, lamp, false, 16));
}

/// A trapped chest whose chunk goes while a player looks in gives no power when
/// it is back.
#[test]
fn a_trapped_chest_closed_while_it_is_away_gives_no_power() {
    use crate::world::ecs::{ChunkData, ChunkManager};
    let mut h = server();
    let lamp = CELL + IVec3::Z;
    set_block(h.world(), CELL, plain("minecraft:trapped_chest"), false);
    set_block(h.world(), lamp, plain("minecraft:redstone_lamp"), false);
    let player = h.player;
    assert!(crate::server::game::containers::open(
        h.world(),
        player,
        CELL
    ));
    assert!(lamp_turns(&mut h, lamp, true, 8));
    let world = h.world();
    let chunk = world
        .resource::<ChunkManager>()
        .get_by_coords(0, 0)
        .unwrap();
    let away = world.entity_mut(chunk).take::<ChunkData>().unwrap();
    let mut windows = world.get_mut::<ContainerWindows>(player).unwrap();
    assert!(windows.close().is_some());
    crate::server::game::containers::tick_block_containers(world);
    world.entity_mut(chunk).insert(away);
    assert!(lamp_turns(&mut h, lamp, false, 16));
    ticks(&mut h, 8);
    assert!(!is(&mut h, lamp, LIT));
}

/// A detector follows the sun, and a click turns it over.
#[test]
fn a_daylight_detector_reads_the_sun() {
    let mut h = server();
    let at = |h: &mut Replay, time: i64| {
        h.world().resource_mut::<WorldTime>().ticks = time;
        ticks(h, 21);
        value(h, CELL, "redstone_signal")
    };
    set_block(h.world(), CELL, plain("minecraft:daylight_detector"), false);
    assert_eq!(at(&mut h, 6_000), StateValue::Int(15));
    assert_eq!(at(&mut h, 18_000), StateValue::Int(0));
    let player = h.player;
    let used = crate::server::game::block_use::used(h.world(), player, CELL);
    assert_eq!(used, Some(false));
    assert!(is(&mut h, CELL, "minecraft:daylight_detector_inverted"));
    assert_eq!(value(&mut h, CELL, "redstone_signal"), StateValue::Int(11));
    assert_eq!(at(&mut h, 6_000), StateValue::Int(0));
}

/// Arrows, minecarts and boats press a wooden plate and not a stone one; a cow
/// presses both.
#[test]
fn only_what_lives_presses_a_stone_plate() {
    let mut h = server();
    let plates = [
        ("minecraft:wooden_pressure_plate", CELL),
        ("minecraft:stone_pressure_plate", CELL - IVec3::Z * 3),
    ];
    for (actor, stone) in [
        ("minecraft:arrow", 0),
        ("minecraft:minecart", 0),
        ("minecraft:boat", 0),
        ("minecraft:cow", 1),
    ] {
        for (plate, at) in plates {
            set_block(h.world(), at, plain(plate), false);
            let on = at.as_dvec3() + DVec3::new(0.5, 0.1, 0.5);
            let pressed = spawn_mob(h.world(), actor, on, 0.0, SpawnCause::Spawned)
                .expect("the actor spawns");
            ticks(&mut h, 2);
            let signal = value(&mut h, at, "redstone_signal");
            let wooden = plate == "minecraft:wooden_pressure_plate";
            let expected = if wooden { 1 } else { stone };
            assert_eq!(signal, StateValue::Int(expected), "{actor} on {plate}");
            h.world().despawn(pressed);
        }
    }
}

/// A line of three strings between two hooks on stone; the hooks.
fn string_line(h: &mut Replay) -> [IVec3; 2] {
    let hooks = [CELL - IVec3::X * 2, CELL + IVec3::X * 2];
    for (hook, wall, direction) in [(hooks[0], IVec3::NEG_X, 3), (hooks[1], IVec3::X, 1)] {
        write_block(h.world(), hook + wall, *STONE, false);
        let facing = json!({"direction": direction});
        set_block(
            h.world(),
            hook,
            state("minecraft:tripwire_hook", &facing),
            false,
        );
    }
    for x in -1..=1 {
        let string = plain("minecraft:trip_wire");
        set_block(h.world(), CELL + IVec3::X * x, string, false);
    }
    for hook in hooks {
        assert_eq!(value(h, hook, "attached_bit"), StateValue::Byte(1));
    }
    hooks
}

/// String a player breaks gives a pulse before its line comes apart; cut with
/// shears it gives none.
#[test]
fn cutting_string_pulls_the_line_unless_it_is_sheared() {
    for sheared in [false, true] {
        let mut h = server();
        let hooks = string_line(&mut h);
        if sheared {
            h.put(0, stack("minecraft:shears", 1));
        } else {
            h.put(0, ItemStack::empty());
        }
        broken_by_player(&mut h, CELL);
        for hook in hooks {
            let powered = StateValue::Byte(u8::from(!sheared));
            assert_eq!(value(&mut h, hook, "powered_bit"), powered);
        }
        ticks(&mut h, 11);
        for hook in hooks {
            assert_eq!(value(&mut h, hook, "powered_bit"), StateValue::Byte(0));
            assert_eq!(value(&mut h, hook, "attached_bit"), StateValue::Byte(0));
        }
    }
}

/// Without one of its hooks a line lets go of the other; two hooks with nothing
/// between them are no line.
#[test]
fn a_line_needs_both_hooks_and_string() {
    let mut h = server();
    let [near, far] = string_line(&mut h);
    broken_by_player(&mut h, far);
    assert_eq!(value(&mut h, near, "attached_bit"), StateValue::Byte(0));
    let string = CELL - IVec3::X;
    assert_eq!(value(&mut h, string, "attached_bit"), StateValue::Byte(0));

    let facing = state("minecraft:tripwire_hook", &json!({"direction": 1}));
    write_block(h.world(), CELL, *STONE, false);
    set_block(h.world(), string, facing, false);
    assert_eq!(value(&mut h, near, "attached_bit"), StateValue::Byte(0));
    assert_eq!(value(&mut h, string, "attached_bit"), StateValue::Byte(0));
}

/// Unstable TNT goes off when a survival player breaks it, and leaves no item;
/// other TNT drops.
#[test]
fn unstable_tnt_goes_off_when_it_is_broken() {
    let mut h = server();
    for unstable in [false, true] {
        let tnt = state("minecraft:tnt", &json!({"explode_bit": unstable}));
        set_block(h.world(), CELL, tnt, false);
        let items = |h: &mut Replay| {
            let world = h.world();
            let mut items = world.query_filtered::<&Position, With<DroppedItem>>();
            items.iter(world).count()
        };
        let before = items(&mut h);
        broken_by_player(&mut h, CELL);
        assert_eq!(items(&mut h) > before, !unstable);
        let world = h.world();
        let primed = world
            .query::<&MobKind>()
            .iter(world)
            .filter(|kind| kind.0.actor_type == ActorType::Tnt)
            .count();
        assert_eq!(primed, usize::from(unstable));
    }
}

/// A projectile drops a dripleaf flat at once, and power lifts it again.
#[test]
fn a_shot_dripleaf_drops_and_power_lifts_it() {
    let mut h = server();
    let grass = plain("minecraft:grass_block");
    write_block(h.world(), CELL - IVec3::Y, grass, false);
    let leaf = json!({"big_dripleaf_head": true});
    let leaf = state("minecraft:big_dripleaf", &leaf);
    set_block(h.world(), CELL, leaf, false);
    let tilt = |h: &mut Replay| value(h, CELL, "big_dripleaf_tilt");
    let above = CELL.as_dvec3() + DVec3::new(0.5, 2.0, 0.5);
    launch_dispensed(
        h.world(),
        &stack("minecraft:snowball", 1),
        above,
        DVec3::NEG_Y,
    )
    .expect("a snowball")
    .expect("dispensers throw snowballs");
    let mut fell = false;
    for _ in 0..12 {
        h.tick();
        fell |= tilt(&mut h) == StateValue::Str("full_tilt");
    }
    assert!(fell);
    let block = plain("minecraft:redstone_block");
    set_block(h.world(), CELL + IVec3::X, block, false);
    ticks(&mut h, 2);
    assert_eq!(tilt(&mut h), StateValue::Str("none"));
}
