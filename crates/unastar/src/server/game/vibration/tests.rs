//! The bounds and data behind [`super`]; what listeners do with it is tested
//! in `mob/tests/{sculk,warden,allay}.rs`.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use serde_json::Value;

use super::muffle::{dampens, is_wool};
use super::{GameEvent, MOST_EVENTS, SculkKind, Vibration, Vibrations, emit};
use crate::registry::BlockRegistry;
use crate::server::game::types::BlockRegistryResource;

fn world() -> World {
    let mut world = World::new();
    world.insert_resource(BlockRegistryResource(
        BlockRegistry::vanilla().clone().into(),
    ));
    world.init_resource::<Vibrations>();
    world
}

/// The vanilla pack marks the wool slabs and stairs as what stops and swallows
/// vibrations, and no other block it ships: those are the ones we call wool.
#[test]
fn wool_is_what_the_vanilla_pack_says_it_is() {
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/vanilla_bp/behavior_pack/blocks"
    );
    let world = world();
    let mut marked = 0;
    for file in std::fs::read_dir(folder).unwrap() {
        let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
        let Ok(document) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let description = &document["minecraft:block"]["description"];
        let Some(name) = description["identifier"].as_str() else {
            continue;
        };
        let Some(block) = BlockRegistry::vanilla().get_by_name(name) else {
            continue;
        };
        let data = &description["internal_vanilla_data"];
        let says = |key: &str| data[key] == Value::Bool(true);
        assert_eq!(is_wool(block), says("can_occlude_vibrations"), "{name}");
        assert_eq!(
            dampens(&world, block.default_state_id),
            says("can_dampen_vibrations"),
            "{name}"
        );
        marked += usize::from(is_wool(block));
    }
    assert_eq!(marked, 48, "a slab, a double slab and stairs in 16 colours");
    for (name, silent) in [
        ("minecraft:red_carpet", true),
        ("minecraft:moss_carpet", false),
        ("minecraft:white_wool", true),
    ] {
        let block = BlockRegistry::vanilla().get_by_name(name).unwrap();
        assert_eq!(dampens(&world, block.default_state_id), silent, "{name}");
    }
}

/// Nothing is kept of what happens where nobody listens, nothing twice, and
/// never more than the bound.
#[test]
fn what_is_kept_for_the_listeners_is_bounded() {
    let mut world = world();
    let step = |x: i32, y: i32| Vibration {
        event: GameEvent::Step,
        at: DVec3::new(f64::from(x), f64::from(y), 0.5),
        source: None,
    };
    emit(&mut world, step(0, 64), None);
    assert!(world.resource::<Vibrations>().emitted.is_empty());
    let sensor = IVec3::new(0, 64, 0);
    let mut ears = world.resource_mut::<Vibrations>();
    ears.blocks
        .entry((0, 0))
        .or_default()
        .insert(sensor, SculkKind::Sensor);
    for _ in 0..3 {
        emit(&mut world, step(0, 64), None);
        emit(&mut world, step(1_000, 64), None);
    }
    assert_eq!(world.resource::<Vibrations>().emitted.len(), 1);
    let nowhere = Vibration {
        at: DVec3::new(f64::NAN, f64::INFINITY, 0.0),
        ..step(0, 0)
    };
    emit(&mut world, nowhere, None);
    for y in 0..i32::try_from(2 * MOST_EVENTS).unwrap() {
        emit(&mut world, step(1, y), None);
    }
    assert_eq!(world.resource::<Vibrations>().emitted.len(), MOST_EVENTS);
}
