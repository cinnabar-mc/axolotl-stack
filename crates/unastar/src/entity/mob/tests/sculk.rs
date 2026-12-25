//! Sculk sensors, shriekers and catalysts in a running server, and what they
//! hear.
//!
//! [`sensors_go_off_when_bds_ones_did`] replays what the redstone and piston
//! sweeps of BDS 1.26.51 recorded by the way: their cells stand 6 blocks
//! apart, so a sensor in one heard a block break or a piston in the next. Everything else
//! holds the blocks to the rules in `server::game::{vibration, sculk}`.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacketData;
use serde_json::Value;
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, arena, block, floor};
use super::pets::wait;
use crate::ecs::events::ServerEvent;
use crate::entity::components::{
    ArmourInventory, EffectType, Effects, GameMode, Health, PlayerInput, PlayerState, Position,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::*;
use crate::entity::systems::BlockSource;
use crate::entity::xp_orb::XpOrb;
use crate::item::ItemStack;
use crate::item::enchant::with_durability_damage;
use crate::item::test_support::stack;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::blocks::{pop_block, set_block};
use crate::server::game::item_use::on_block::use_on_block;
use crate::server::game::item_use::{ItemUseQueue, UseRequest};
use crate::server::game::jukebox::use_jukebox;
use crate::server::game::vibration::{GameEvent, at_block};
use crate::server::game::{commit_block_event, sculk};
use crate::world::rules::Difficulty;

const SENSOR: IVec3 = IVec3::new(0, 64, 0);
const NOON: i64 = 6_000;

/// `name` with `states` instead of its defaults.
fn state(name: &str, states: &[(&str, StateValue)]) -> u32 {
    let entry = BlockRegistry::vanilla().get_by_name(name).unwrap();
    states
        .iter()
        .fold(entry.default_state_id, |state, (property, value)| {
            entry
                .with_state_value(state, property, *value)
                .unwrap_or_else(|| panic!("{name} has no {property} {value:?}"))
        })
}

/// Set a block as a plugin does: nobody hears it.
fn put(a: &mut Arena, pos: IVec3, state: u32) {
    set_block(a.world(), pos, state, false);
}

fn value(a: &mut Arena, pos: IVec3, property: &str) -> Option<StateValue> {
    let world = a.world();
    let state = world.block_at(pos)?;
    world
        .registry()
        .get_by_runtime_id(state)?
        .state_value(state, property)
}

fn phase(a: &mut Arena) -> i32 {
    match value(a, SENSOR, "sculk_sensor_phase") {
        Some(StateValue::Int(phase)) => phase,
        other => panic!("no sensor: {other:?}"),
    }
}

/// Whether the resting sensor goes off within `ticks`; it then comes to rest.
fn goes_off(a: &mut Arena, ticks: u64) -> bool {
    for _ in 0..ticks {
        a.ticks(1);
        if phase(a) != 0 {
            wait(a, 60, "it rests again", |a| phase(a) == 0);
            return true;
        }
    }
    false
}

/// A floor by day with a resting sensor on it; the player, who builds in
/// survival, stands off to one side.
fn with_sensor(seed: u64, sensor: u32) -> Arena {
    let mut a = floor(seed, Difficulty::Easy, GameMode::Survival);
    crate::world::clock::set_time(a.world(), NOON);
    a.world()
        .resource_mut::<crate::world::rules::GameRules>()
        .do_mob_spawning = false;
    a.move_player(DVec3::new(2.5, SURFACE, 4.5));
    let player = a.player;
    a.world()
        .entity_mut(player)
        .insert((PlayerState::default(), PlayerInput::default()));
    put(&mut a, SENSOR, sensor);
    a.ticks(2);
    a
}

/// The player breaks the block at `pos`, which is a `name`.
fn break_by_player(a: &mut Arena, pos: IVec3, name: &str) {
    let block_id = block(name);
    put(a, pos, block_id);
    let entity = a.player;
    let event = ServerEvent::BlockBreak {
        entity,
        player_id: String::new(),
        position: (pos.x, pos.y, pos.z),
        block_id,
    };
    commit_block_event(a.world(), &event);
    assert_ne!(a.world().block_at(pos), Some(block_id), "{name} broke");
}

/// What a player puts on and takes off is heard, that it wears is not; so are its
/// elytra while it glides, a goat horn and a disc that goes in and comes out.
#[test]
fn a_sensor_hears_armour_wings_horns_and_discs() {
    let mut a = with_sensor(340, block("minecraft:sculk_sensor"));
    let player = a.player;
    a.world().entity_mut(player).insert(ArmourInventory::new());
    assert!(!goes_off(&mut a, 10), "what it came with");
    let wear = |a: &mut Arena, helmet: ItemStack| {
        let mut armour = a.world().get_mut::<ArmourInventory>(player).unwrap();
        armour.set_helmet(helmet).unwrap();
    };
    let helmet = stack("minecraft:iron_helmet", 1);
    wear(&mut a, helmet.clone());
    assert!(goes_off(&mut a, 12), "a helmet goes on");
    wear(&mut a, with_durability_damage(&helmet, 5));
    assert!(!goes_off(&mut a, 12), "it only wore");
    wear(&mut a, ItemStack::empty());
    assert!(goes_off(&mut a, 12), "the helmet comes off");

    a.hold("minecraft:goat_horn", 1);
    a.ticks(2);
    let mut queue = a.world().resource_mut::<ItemUseQueue>();
    queue.0.push((player, UseRequest::UseAir));
    assert!(goes_off(&mut a, 12), "a horn");

    let jukebox = IVec3::new(3, 64, 0);
    put(&mut a, jukebox, block("minecraft:jukebox"));
    a.ticks(2);
    a.hold("minecraft:music_disc_cat", 1);
    for what in ["in", "out"] {
        assert!(use_jukebox(a.world(), player, jukebox, 1), "{what}");
        assert!(goes_off(&mut a, 12), "a disc {what}");
    }

    let mut armour = a.world().get_mut::<ArmourInventory>(player).unwrap();
    armour.set_chestplate(stack("minecraft:elytra", 1)).unwrap();
    assert!(goes_off(&mut a, 12), "the elytra goes on");
    a.world().get_mut::<PlayerState>(player).unwrap().gliding = true;
    assert!(goes_off(&mut a, 24), "it glides");
}

/// The trace of the measured circuit `[kind, name, ...]` of `file`.
fn trace(file: &str, kind: &str, name: &str) -> Vec<Value> {
    let path = format!(
        "{}/../unastar-data/data/measured/{file}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).unwrap();
    let measured: Value = serde_json::from_str(&text).unwrap();
    let rows = measured["rows"].as_array().unwrap();
    let row = rows
        .iter()
        .find(|row| row[0][0] == kind && row[0][1] == name)
        .unwrap_or_else(|| panic!("{file} has no {kind} {name}"));
    row[3].as_array().unwrap().clone()
}

/// The sensor of a cell goes off 6 ticks after a block breaks 6 blocks away in
/// the next cell, stays active for 30 ticks (a calibrated one 10) and cools
/// down for 10, tick by tick as BDS 1.26.51 recorded it.
#[test]
fn sensors_go_off_when_bds_ones_did() {
    let cut = "redstone/redstone_dust_cut";
    let pistons = "pistons/pistons_blocks";
    for (file, kind, sensor, neighbour, watched) in [
        (cut, "cut", "calibrated_sculk_sensor", "cactus", 3),
        (cut, "cut", "sculk_sensor", "shelf_mushroom", 3),
        (pistons, "block", "calibrated_sculk_sensor", "cactus", 2),
    ] {
        let case = format!("{sensor} beside {neighbour} in {file}");
        let changes = |name: &str| -> Vec<Value> {
            trace(file, kind, name)
                .into_iter()
                .filter(|change| change[1] == watched && change[0] != 0)
                .collect()
        };
        let broke = changes(neighbour)[0][0].as_u64().unwrap();
        let expected: Vec<(u64, i64)> = changes(sensor)
            .iter()
            .map(|change| {
                let phase = change[3]["sculk_sensor_phase"].as_i64().unwrap();
                (change[0].as_u64().unwrap(), phase)
            })
            .collect();
        assert!(!expected.is_empty(), "{case}: BDS's went off");

        let name = format!("minecraft:{sensor}");
        let mut a = with_sensor(701, block(&name));
        let beside = SENSOR - IVec3::Z * 6;
        let cactus = block("minecraft:cactus");
        a.set_block(beside, "minecraft:cactus");
        let mut ours = Vec::new();
        let mut last = 0;
        for tick in 1..=expected.last().unwrap().0 {
            if tick == broke {
                pop_block(a.world(), beside, cactus);
            }
            a.ticks(1);
            let phase = phase(&mut a);
            if phase != last {
                ours.push((tick, i64::from(phase)));
                last = phase;
            }
        }
        assert_eq!(ours, expected, "{case}");
    }
}

/// A piston that extends beside the next cell, 6.08 blocks away, sets a sensor
/// off 7 ticks later: a block begun counts whole (`pistons_blocks`, the sensor
/// in the cell beside the one of the sandstone wall).
#[test]
fn a_piston_is_heard_when_bds_heard_it() {
    let pistons = "pistons/pistons_blocks";
    let extended = trace(pistons, "block", "sandstone_wall")
        .iter()
        .find(|change| change[0] != 0 && change[1] == 2)
        .and_then(|change| change[0].as_u64())
        .unwrap();
    let phases: Vec<(u64, i64)> = trace(pistons, "block", "sculk_sensor")
        .iter()
        .filter(|change| change[0] != 0 && change[1] == 2)
        .map(|change| {
            let phase = change[3]["sculk_sensor_phase"].as_i64().unwrap();
            (change[0].as_u64().unwrap() - extended, phase)
        })
        .collect();
    assert_eq!(phases, [(7, 1), (37, 2)]);

    let mut a = with_sensor(713, block("minecraft:sculk_sensor"));
    // The sensor stands where the piston's head goes, a cell further on.
    let piston = SENSOR - IVec3::X + IVec3::Z * -6;
    let facing = [("facing_direction", StateValue::Int(4))];
    put(&mut a, piston, state("minecraft:sticky_piston", &facing));
    a.ticks(4);
    put(&mut a, piston - IVec3::X, block("minecraft:redstone_block"));
    let resting = a.world().block_at(piston + IVec3::X);
    wait(&mut a, 10, "it extends", |a| {
        a.world().block_at(piston + IVec3::X) != resting
    });
    let mut ours = Vec::new();
    let mut last = 0;
    for tick in 1..=phases[1].0 {
        a.ticks(1);
        let phase = phase(&mut a);
        if phase != last {
            ours.push((tick, i64::from(phase)));
            last = phase;
        }
    }
    assert_eq!(ours, phases);
}

/// Sensors shut in behind wool use up the looks for wool of their own chunk,
/// not those of a sensor in the next one.
#[test]
fn listeners_behind_wool_do_not_deafen_the_others() {
    let mut a = with_sensor(714, block("minecraft:sculk_sensor"));
    let wool = block("minecraft:white_wool");
    let sensor = block("minecraft:sculk_sensor");
    for x in -10..=2 {
        for z in -7..=6 {
            put(&mut a, IVec3::new(x, 66, z), wool);
        }
    }
    for x in -8..0 {
        for z in -4..4 {
            put(&mut a, IVec3::new(x, 67, z), sensor);
            put(&mut a, IVec3::new(x, 68, z), sensor);
        }
    }
    a.ticks(2);
    for z in -4..4 {
        at_block(
            a.world(),
            IVec3::new(-4, 64, z),
            GameEvent::BlockChange,
            None,
        );
    }
    assert!(goes_off(&mut a, 10), "the sensor in the open hears it");
    for x in -8..0 {
        let shut_in = sculk::comparator_signal(a.world(), IVec3::new(x, 67, 0));
        assert_eq!(shut_in, Some(0), "wool is under it");
    }
}

/// What items do to blocks is heard where it happens.
#[test]
fn items_used_on_blocks_are_heard() {
    let ground = SENSOR + IVec3::new(3, -1, 0);
    for (on, item) in [
        ("grass_block", "iron_hoe"),
        ("grass_block", "iron_shovel"),
        ("oak_log", "iron_axe"),
        ("copper_block", "honeycomb"),
        ("exposed_copper", "iron_axe"),
        ("pumpkin", "shears"),
        ("stone", "flint_and_steel"),
        ("grass_block", "bone_meal"),
        ("stone", "powder_snow_bucket"),
    ] {
        let mut a = with_sensor(715, block("minecraft:sculk_sensor"));
        put(&mut a, ground, block(&format!("minecraft:{on}")));
        a.hold(&format!("minecraft:{item}"), 1);
        a.ticks(2);
        let player = a.player;
        assert!(
            use_on_block(a.world(), player, ground, 1),
            "{item} on {on} does something"
        );
        assert!(goes_off(&mut a, 10), "{item} on {on}");
    }
}

/// A sensor broken while it is active leaves nothing behind: a new one in its
/// place is at rest and has its whole time.
#[test]
fn a_broken_sensor_leaves_no_power_and_no_deadline() {
    let mut a = with_sensor(716, block("minecraft:sculk_sensor"));
    break_by_player(&mut a, SENSOR + IVec3::Z * 4, "minecraft:stone");
    wait(&mut a, 10, "it goes off", |a| phase(a) == 1);
    a.ticks(20);
    put(&mut a, SENSOR, block("minecraft:air"));
    assert_eq!(sculk::power(a.world(), SENSOR), 0);
    put(&mut a, SENSOR, block("minecraft:sculk_sensor"));
    break_by_player(&mut a, SENSOR + IVec3::Z * 4, "minecraft:stone");
    wait(&mut a, 10, "the new one goes off", |a| phase(a) == 1);
    a.ticks(28);
    assert_eq!(phase(&mut a), 1, "the old deadline is gone");
}

/// A repeater that switches, a lamp that lights and blocks a plugin sets right
/// beside a sensor are silent: BDS 1.26.51's sensor stayed at rest between them
/// for the 20 ticks of its sweep.
#[test]
fn circuits_and_plugins_are_silent() {
    let recorded = trace("redstone/redstone_conductors", "block", "sculk_sensor");
    let moved = recorded
        .iter()
        .any(|change| change[1] == 2 && change[0] != 0);
    assert!(!moved, "{recorded:?}");
    let mut a = with_sensor(702, block("minecraft:sculk_sensor"));
    let repeater = state(
        "minecraft:unpowered_repeater",
        &[("minecraft:cardinal_direction", StateValue::Str("west"))],
    );
    put(&mut a, SENSOR - IVec3::X, repeater);
    put(&mut a, SENSOR + IVec3::X, block("minecraft:redstone_lamp"));
    a.ticks(2);
    put(
        &mut a,
        SENSOR - IVec3::X * 2,
        block("minecraft:redstone_block"),
    );
    assert!(!goes_off(&mut a, 20));
    let powered = a.world().block_at(SENSOR - IVec3::X).unwrap();
    assert!(
        a.world()
            .registry()
            .is(powered, crate::registry::block::BlockId::POWERED_REPEATER)
    );
}

/// An active sensor powers what is around it by how near the vibration began,
/// a comparator reads what it was, and both end with the active phase.
#[test]
fn an_active_sensor_powers_dust_and_tells_a_comparator_what_it_heard() {
    let mut a = with_sensor(703, block("minecraft:sculk_sensor"));
    let dust = SENSOR + IVec3::X;
    put(&mut a, dust, block("minecraft:redstone_wire"));
    a.ticks(4);
    // Breaking a block 4 of 8 blocks away: 15 - 7, frequency 12.
    break_by_player(&mut a, SENSOR + IVec3::Z * 4, "minecraft:stone");
    wait(&mut a, 10, "it goes off", |a| phase(a) == 1);
    assert_eq!(sculk::power(a.world(), SENSOR), 8);
    assert_eq!(sculk::comparator_signal(a.world(), SENSOR), Some(12));
    a.ticks(3);
    let level = |a: &mut Arena| value(a, dust, "redstone_signal");
    assert_eq!(level(&mut a), Some(StateValue::Int(8)));
    wait(&mut a, 30, "it cools down", |a| phase(a) == 2);
    assert_eq!(sculk::comparator_signal(a.world(), SENSOR), Some(0));
    a.ticks(3);
    assert_eq!(level(&mut a), Some(StateValue::Int(0)));
}

/// With a signal at its back a calibrated sensor takes only that frequency; it
/// does not power that side.
#[test]
fn a_calibrated_sensor_takes_the_frequency_at_its_input() {
    let south = [("minecraft:cardinal_direction", StateValue::Str("south"))];
    let sensor = state("minecraft:calibrated_sculk_sensor", &south);
    let mut a = with_sensor(704, sensor);
    let stone = SENSOR + IVec3::Z * 4;
    let back = SENSOR - IVec3::Z;
    put(&mut a, back, block("minecraft:redstone_block"));
    a.ticks(4);
    break_by_player(&mut a, stone, "minecraft:stone");
    assert!(!goes_off(&mut a, 20), "15 is not a break");
    // Four dusts from the block: 15, 14, 13 and, at the input, 12.
    put(&mut a, back, block("minecraft:redstone_wire"));
    for step in 2..=4 {
        put(
            &mut a,
            SENSOR - IVec3::Z * step,
            block("minecraft:redstone_wire"),
        );
    }
    put(
        &mut a,
        SENSOR - IVec3::Z * 5,
        block("minecraft:redstone_block"),
    );
    a.ticks(6);
    assert_eq!(
        value(&mut a, back, "redstone_signal"),
        Some(StateValue::Int(12))
    );
    break_by_player(&mut a, stone, "minecraft:stone");
    assert!(goes_off(&mut a, 20), "12 is");
}

/// Amethyst beside a sensor passes what it took on, at its frequency, to a
/// sensor out of reach of the noise.
#[test]
fn amethyst_passes_a_vibration_on() {
    for amethyst in [false, true] {
        let mut a = with_sensor(712, block("minecraft:sculk_sensor"));
        let second = SENSOR - IVec3::X * 8;
        put(&mut a, second, block("minecraft:sculk_sensor"));
        if amethyst {
            let beside = SENSOR - IVec3::X;
            put(&mut a, beside, block("minecraft:amethyst_block"));
        }
        a.ticks(2);
        break_by_player(&mut a, SENSOR + IVec3::Z * 4, "minecraft:stone");
        wait(&mut a, 10, "the first goes off", |a| phase(a) == 1);
        a.ticks(9);
        let heard = sculk::comparator_signal(a.world(), second);
        assert_eq!(heard, Some(if amethyst { 12 } else { 0 }));
    }
}

/// Wool on the way, wool itself and a sneaking player are not heard; the same
/// break and the same steps without them are.
#[test]
fn wool_and_sneaking_keep_quiet() {
    let mut a = with_sensor(705, block("minecraft:sculk_sensor"));
    let stone = SENSOR + IVec3::Z * 4;
    let between = SENSOR + IVec3::Z * 2;
    put(&mut a, between, block("minecraft:white_wool"));
    break_by_player(&mut a, stone, "minecraft:stone");
    assert!(!goes_off(&mut a, 20), "wool is in the way");
    put(&mut a, between, block("minecraft:air"));
    break_by_player(&mut a, stone, "minecraft:white_wool");
    assert!(!goes_off(&mut a, 20), "wool breaks in silence");
    break_by_player(&mut a, stone, "minecraft:stone");
    assert!(goes_off(&mut a, 20), "stone does not");

    let player = a.player;
    let mut walk = |sneaking: bool| {
        let mut heard = false;
        for tick in 0..60 {
            let world = a.world();
            world.get_mut::<PlayerState>(player).unwrap().sneaking = sneaking;
            world.get_mut::<PlayerInput>(player).unwrap().on_ground = true;
            a.move_player(DVec3::new(-3.0 + 0.1 * f64::from(tick), SURFACE, 4.5));
            a.ticks(1);
            heard |= phase(&mut a) != 0;
        }
        heard
    };
    assert!(!walk(true), "sneaking");
    assert!(walk(false), "walking");
}

/// `game_event_movement_tracking`: the wings of those who have it are heard in
/// the air. A cow in the air makes no sound, nor does a vex, which steps and
/// swims in silence too.
#[test]
fn wing_beats_are_heard() {
    for (identifier, heard) in [
        ("minecraft:allay", true),
        ("minecraft:bat", true),
        ("minecraft:bee", true),
        ("minecraft:chicken", true),
        ("minecraft:parrot", true),
        ("minecraft:phantom", true),
        ("minecraft:ender_dragon", true),
        ("minecraft:cow", false),
        ("minecraft:vex", false),
    ] {
        let mut a = with_sensor(711, block("minecraft:sculk_sensor"));
        let mob = a.adult(identifier, DVec3::new(-4.0, 66.0, 2.5));
        a.world()
            .entity_mut(mob)
            .remove::<(ai::MobBrain, crate::entity::dragon::Dragon)>();
        let mut went_off = false;
        for tick in 0..32 {
            let at = DVec3::new(-4.0 + 0.25 * f64::from(tick), 66.0, 2.5);
            a.world().get_mut::<Position>(mob).unwrap().0 = at;
            a.ticks(1);
            went_off |= phase(&mut a) != 0;
        }
        assert_eq!(went_off, heard, "{identifier}");
    }
}

/// Getting on and off a mount, a teleport and a bell are heard. Somebody a command
/// seats is not heard getting on.
#[test]
fn mounts_teleports_and_bells_are_heard() {
    use crate::entity::mob::life::teleport::teleport_to;
    use crate::entity::riding::{Boarding, Leave, dismount, mount};
    use crate::server::game::utility::ring_powered_bell;
    let mut a = with_sensor(712, block("minecraft:sculk_sensor"));
    let place = DVec3::new(3.5, SURFACE, 0.5);
    let cart = a.adult("minecraft:minecart", place);
    assert!(!goes_off(&mut a, 60), "nothing happens");
    let player = a.player;
    for (boarding, heard) in [(Boarding::Placed, false), (Boarding::Asked, true)] {
        mount(a.world(), player, cart, boarding).unwrap();
        assert_eq!(goes_off(&mut a, 20), heard, "{boarding:?}");
        assert!(dismount(a.world(), player, Leave::Asked));
        assert!(goes_off(&mut a, 20), "getting off");
    }
    a.world().despawn(cart);

    let enderman = a.adult("minecraft:enderman", place);
    // It would teleport by itself before.
    a.world()
        .entity_mut(enderman)
        .remove::<(ai::MobBrain, components::TeleportConfig)>();
    a.ticks(60);
    wait(&mut a, 60, "it rests", |a| phase(a) == 0);
    let away = DVec3::new(-12.5, SURFACE, -12.5);
    assert!(teleport_to(a.world(), enderman, away));
    assert!(goes_off(&mut a, 20), "where it left from");
    a.world().despawn(enderman);

    let bell = IVec3::new(4, 64, 0);
    put(&mut a, bell, block("minecraft:bell"));
    assert!(!goes_off(&mut a, 60), "a plugin's block");
    ring_powered_bell(a.world(), bell);
    assert!(goes_off(&mut a, 20), "the bell");
}

/// A sensor saved in the middle of its active phase comes to rest.
#[test]
fn a_sensor_loaded_while_active_comes_to_rest() {
    let active = state(
        "minecraft:sculk_sensor",
        &[("sculk_sensor_phase", StateValue::Int(1))],
    );
    let mut a = arena(706, Difficulty::Easy, GameMode::Creative, move |pos| {
        (pos == SENSOR).then_some(active)
    });
    assert_eq!(phase(&mut a), 1);
    wait(&mut a, 15, "it rests", |a| phase(a) == 0);
}

/// The names of the level sounds the player heard since the last call.
fn sounds(a: &mut Arena) -> Vec<String> {
    a.packets()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) => Some(sound.sound_event.to_string()),
            _ => None,
        })
        .collect()
}

fn wardens(a: &mut Arena) -> Vec<Entity> {
    let world = a.world();
    let mut mobs = world.query::<(Entity, &MobKind)>();
    mobs.iter(world)
        .filter(|(_, kind)| kind.0.identifier.as_ref() == "minecraft:warden")
        .map(|(mob, _)| mob)
        .collect()
}

fn darkness(a: &mut Arena) -> bool {
    let darkness = EffectType::from_name("darkness").unwrap();
    let player = a.player;
    a.world()
        .get::<Effects>(player)
        .is_some_and(|effects| effects.has(darkness))
}

/// A player stands on a shrieker the world grew: it warns three times, each
/// nearer, with darkness, and the fourth time a warden comes out of the ground.
/// One that cannot summon only shrieks.
#[test]
fn a_shrieker_warns_three_times_and_then_brings_the_warden() {
    for natural in [false, true] {
        let mut a = with_sensor(707, block("minecraft:air"));
        a.world()
            .resource_mut::<crate::world::rules::GameRules>()
            .do_mob_spawning = true;
        let player = a.player;
        a.world().entity_mut(player).insert(Health::new(10_000.0));
        let can_summon = StateValue::Byte(u8::from(natural));
        let shrieker = state("minecraft:sculk_shrieker", &[("can_summon", can_summon)]);
        put(&mut a, SENSOR, shrieker);
        a.world().get_mut::<PlayerInput>(player).unwrap().on_ground = true;
        a.packets();
        let mut calls = Vec::new();
        for _ in 0..720 {
            // It is half a block high.
            a.move_player(DVec3::new(0.5, SURFACE + 0.5, 0.5));
            a.ticks(1);
            calls.extend(
                sounds(&mut a)
                    .into_iter()
                    .filter(|sound| sound.starts_with("nearby_") || sound.ends_with("shriek")),
            );
            if !wardens(&mut a).is_empty() {
                break;
            }
        }
        if !natural {
            assert!(calls.len() > 3, "it goes on shrieking: {calls:?}");
            assert!(calls.iter().all(|call| call.ends_with("shriek")));
            assert!(!darkness(&mut a));
            assert!(wardens(&mut a).is_empty());
            continue;
        }
        let shriek = "block.sculk_shrieker.shriek";
        assert_eq!(
            calls,
            [
                shriek,
                "nearby_close",
                shriek,
                "nearby_closer",
                shriek,
                "nearby_closest",
                shriek,
            ]
        );
        assert!(darkness(&mut a));
        let found = wardens(&mut a);
        assert_eq!(found.len(), 1);
        let warden = found[0];
        a.ticks(2);
        let emerging = jolyne::valentine::actor_flags::EMERGING;
        let flags = a.world().get::<ActorFlags>(warden).unwrap();
        assert_eq!(flags.get(emerging), Ok(true), "out of the ground");
    }
}

/// What a player does near a sensor reaches a shrieker beside the sensor; what
/// happens by itself does not.
#[test]
fn a_shrieker_answers_sensors_that_heard_a_player() {
    let mut a = with_sensor(708, block("minecraft:sculk_sensor"));
    let shrieker = SENSOR + IVec3::X;
    put(&mut a, shrieker, block("minecraft:sculk_shrieker"));
    a.ticks(2);
    let stone = SENSOR + IVec3::Z * 4;
    let shrieks = |a: &mut Arena| value(a, shrieker, "active") == Some(StateValue::Byte(1));
    a.set_block(stone, "minecraft:stone");
    pop_block(a.world(), stone, block("minecraft:stone"));
    for _ in 0..60 {
        a.ticks(1);
        assert!(!shrieks(&mut a), "nobody did it");
    }
    break_by_player(&mut a, stone, "minecraft:stone");
    wait(&mut a, 10, "it shrieks", shrieks);
    a.ticks(88);
    assert!(shrieks(&mut a), "for 90 ticks");
    a.ticks(4);
    assert!(!shrieks(&mut a));
}

/// Kill a cow at `feet`, and count the experience on the ground after its
/// death.
fn experience_of_a_cow(a: &mut Arena, feet: DVec3, by_player: bool) -> u32 {
    let player = a.player;
    let cow = a.adult("minecraft:cow", feet);
    let hit = combat::Hit {
        damage: 1_000.0,
        cause: ActorDamageCause::Override,
        attacker: by_player.then_some(player),
        by_player,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    };
    combat::hurt_mob(a.world(), cow, hit);
    a.ticks(u64::from(constants::DEATH_TICKS) + 1);
    let world = a.world();
    let mut orbs = world.query::<&XpOrb>();
    orbs.iter(world).map(|orb| orb.value).sum()
}

/// A death within 8 blocks of a catalyst makes it bloom and turns the ground
/// into sculk, whoever killed the mob, and leaves no experience; one farther
/// off drops its experience and grows nothing.
#[test]
fn a_catalyst_takes_the_experience_and_grows_sculk() {
    let sculk_around = |a: &mut Arena| {
        let world = a.world();
        let is_sculk = |x, z| {
            let state = world.block_at(IVec3::new(x, 63, z)).unwrap();
            world
                .registry()
                .is(state, crate::registry::block::BlockId::SCULK)
        };
        (-14..14)
            .flat_map(|x| (-14..14).map(move |z| (x, z)))
            .filter(|&(x, z)| is_sculk(x, z))
            .count()
    };
    let bloom = |a: &mut Arena| value(a, SENSOR, "bloom");
    for by_player in [false, true] {
        let mut a = with_sensor(709, block("minecraft:sculk_catalyst"));
        a.move_player(DVec3::new(-12.5, SURFACE, -12.5));
        let far = experience_of_a_cow(&mut a, DVec3::new(10.5, SURFACE, 0.5), true);
        assert!((1..=3).contains(&far), "{far} dropped out of reach");
        assert_eq!(sculk_around(&mut a), 0);
        assert_eq!(bloom(&mut a), Some(StateValue::Byte(0)));
        let world = a.world();
        let orbs: Vec<Entity> = world
            .query_filtered::<Entity, With<XpOrb>>()
            .iter(world)
            .collect();
        for orb in orbs {
            world.despawn(orb);
        }

        let near = experience_of_a_cow(&mut a, DVec3::new(5.5, SURFACE, 0.5), by_player);
        assert_eq!(near, 0, "by a player: {by_player}");
        assert!(sculk_around(&mut a) > 0, "by a player: {by_player}");
        assert_eq!(bloom(&mut a), Some(StateValue::Byte(0)), "it faded");
        // All of it is spent some time, and it never turns more than it had.
        a.ticks(400);
        assert!(sculk_around(&mut a) <= 3);
    }
}

/// Thousands of vibrations in every tick set a sensor off as one does: once in
/// the 40 ticks it needs to rest again.
#[test]
fn a_flood_of_vibrations_sets_a_sensor_off_once() {
    let mut a = with_sensor(710, block("minecraft:sculk_sensor"));
    let mut went_off = 0;
    let mut last = 0;
    for _ in 0..38 {
        for x in -8..8 {
            for y in 64..80 {
                for z in -8..8 {
                    let pos = IVec3::new(x, y, z);
                    at_block(a.world(), pos, GameEvent::BlockChange, None);
                }
            }
        }
        a.ticks(1);
        let phase = phase(&mut a);
        went_off += u32::from(phase == 1 && last != 1);
        last = phase;
    }
    assert_eq!(went_off, 1);
}
