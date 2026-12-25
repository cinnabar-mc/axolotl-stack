//! The blocks of this module in a running server.

use glam::{DVec3, IVec3};
use serde_json::json;
use unastar_data::game_rules::GameRuleValue;

use super::dripstone;
use crate::ecs::events::ServerEvent;
use crate::entity::components::{EffectType, Effects, GameMode, Position};
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::player_life::environment::PlayerFall;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::{LiquidKind, StateValue};
use crate::server::game::block_update::tests::state;
use crate::server::game::blocks::{commit_block_event, set_block, write_block};
use crate::server::game::capture_replay::{FEET, Replay};
use crate::server::game::client_packets::permissions::{
    Access, MEMBER_ABILITIES, access_of, set_access,
};
use crate::server::game::liquids::{place_source, take_source};
use crate::server::game::random_ticks::tests::Mix;
use crate::server::game::random_ticks::{Live, random_tick};
use crate::world::chunk::blocks::{AIR, LAVA, STONE, WATER};
use crate::world::rules::{GameRules, WorldTime};

/// In reach of the player, away from its feet.
const CELL: IVec3 = IVec3::new(3, -60, 2);

const NOON: i64 = 6_000;
const MIDNIGHT: i64 = 18_000;

/// A server where nothing grows or falls by itself.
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

fn name(h: &mut Replay, pos: IVec3) -> &'static str {
    let state = h.world().block_at(pos).expect("a loaded column");
    &BlockRegistry::vanilla()
        .get_by_runtime_id(state)
        .unwrap()
        .string_id
}

fn value(h: &mut Replay, pos: IVec3, property: &str) -> StateValue {
    let state = h.world().block_at(pos).expect("a loaded column");
    BlockRegistry::vanilla()
        .get_by_runtime_id(state)
        .unwrap()
        .state_value(state, property)
        .expect(property)
}

/// Random ticks for the block at `pos` until `done`.
fn tick_until(h: &mut Replay, pos: IVec3, mut done: impl FnMut(&mut Replay) -> bool) -> bool {
    let mut rng = Mix(5);
    for _ in 0..20_000 {
        if done(h) {
            return true;
        }
        let state = h.world().block_at(pos).expect("a loaded column");
        random_tick(&mut Live(h.world()), pos, state, &mut rng);
    }
    false
}

/// A sponge set beside water takes it, six steps far, and is wet; one that
/// stands dry takes the water that comes later.
#[test]
fn a_sponge_takes_up_the_water_around_it() {
    let mut h = server();
    for up in 1..=8 {
        write_block(h.world(), CELL + IVec3::Y * up, *WATER, false);
    }
    set_block(h.world(), CELL, plain("minecraft:sponge"), false);
    ticks(&mut h, 2);
    assert_eq!(name(&mut h, CELL), "minecraft:wet_sponge");
    for up in 1..=6 {
        assert_eq!(name(&mut h, CELL + IVec3::Y * up), "minecraft:air", "{up}");
    }
    assert_eq!(name(&mut h, CELL + IVec3::Y * 7), "minecraft:water");
    // A wet one takes nothing.
    ticks(&mut h, 2);
    assert_eq!(name(&mut h, CELL + IVec3::Y * 7), "minecraft:water");

    let dry = IVec3::new(-3, -60, -3);
    set_block(h.world(), dry, plain("minecraft:sponge"), false);
    ticks(&mut h, 3);
    assert_eq!(name(&mut h, dry), "minecraft:sponge");
    assert!(place_source(h.world(), dry + IVec3::X, LiquidKind::Water).is_some());
    ticks(&mut h, 2);
    assert_eq!(name(&mut h, dry), "minecraft:wet_sponge");
    assert_eq!(name(&mut h, dry + IVec3::X), "minecraft:air");
}

/// BDS turns farmland and paths to dirt at the first change once a stone lies on
/// them (`support.json`, replayed in `block_update::tests`); a crop does not.
#[test]
fn a_solid_block_turns_farmland_and_paths_to_dirt() {
    let mut h = server();
    for soil in ["minecraft:farmland", "minecraft:grass_path"] {
        set_block(h.world(), CELL, plain(soil), false);
        set_block(h.world(), CELL + IVec3::Y, plain("minecraft:torch"), false);
        assert_eq!(name(&mut h, CELL), soil);
        set_block(h.world(), CELL + IVec3::Y, *STONE, false);
        assert_eq!(name(&mut h, CELL), "minecraft:dirt", "{soil}");
        set_block(h.world(), CELL + IVec3::Y, *AIR, false);
    }
}

/// A cow that falls three blocks tramples the farmland it lands on, and its
/// wheat goes; not with `mobGriefing` off.
#[test]
fn a_falling_cow_tramples_farmland() {
    let mut h = server();
    let field = |h: &mut Replay| {
        let mut left = 0;
        for x in 1..=5 {
            for z in 0..=4 {
                left += usize::from(name(h, IVec3::new(x, -60, z)) == "minecraft:farmland");
            }
        }
        left
    };
    for griefing in [false, true] {
        for x in 1..=5 {
            for z in 0..=4 {
                let at = IVec3::new(x, -60, z);
                write_block(h.world(), at, plain("minecraft:farmland"), false);
                write_block(h.world(), at + IVec3::Y, plain("minecraft:wheat"), false);
            }
        }
        h.world().resource_mut::<GameRules>().mob_griefing = griefing;
        let above = CELL.as_dvec3() + DVec3::new(0.5, 4.0, 0.5);
        let cow =
            spawn_mob(h.world(), "minecraft:cow", above, 0.0, SpawnCause::Spawned).expect("a cow");
        for _ in 0..30 {
            if field(&mut h) < 25 {
                break;
            }
            h.tick();
        }
        assert_eq!(field(&mut h) < 25, griefing, "mobGriefing {griefing}");
        // Dirt lifts it by the sixteenth that farmland is lower, and holds it.
        let top = if griefing { -59.0 } else { -59.0625 };
        for _ in 0..2 {
            let feet = h.world().get::<Position>(cow).unwrap().0;
            assert!((feet.y - top).abs() < 1.0e-6, "at {feet}");
            h.tick();
        }
        h.world().despawn(cow);
    }
}

/// A player lands on farmland after `fallen` blocks; whether it tramples it, and
/// where the player's feet are then.
fn land_on_farmland(h: &mut Replay, fallen: f64) -> (bool, f64) {
    let at = FEET.floor().as_ivec3();
    write_block(h.world(), at, plain("minecraft:farmland"), false);
    let player = h.player;
    let eyes = FEET + DVec3::Y * (15.0 / 16.0 + crate::entity::PLAYER_EYE_HEIGHT);
    h.world().get_mut::<Position>(player).unwrap().0 = eyes;
    h.world().get_mut::<PlayerFall>(player).unwrap().landing = Some(fallen);
    h.drain();
    ticks(h, 1);
    let feet = h.world().get::<Position>(player).unwrap().0.y - crate::entity::PLAYER_EYE_HEIGHT;
    (name(h, at) == "minecraft:dirt", feet)
}

/// A player that tramples farmland is lifted onto the dirt, and its client told;
/// a creative one tramples too, one that may not build does not.
#[test]
fn a_player_is_lifted_by_the_dirt_it_makes() {
    use jolyne::valentine::McpePacketData;
    let mut h = server();
    let (trampled, feet) = land_on_farmland(&mut h, 2.0);
    assert!(trampled);
    assert!((feet + 59.0).abs() < 1.0e-6, "{feet}");
    let mut moves = h.drain().into_iter().filter_map(|packet| match packet {
        McpePacketData::MovePlayerPacket(told) => Some(told.position.y),
        _ => None,
    });
    let eyes = -59.0 + crate::entity::PLAYER_EYE_HEIGHT as f32;
    assert!(moves.any(|y| (y - eyes).abs() < 1.0e-3), "it is told");

    let (trampled, feet) = land_on_farmland(&mut h, 0.4);
    assert!(!trampled && (feet + 59.0625).abs() < 1.0e-6, "{feet}");

    let player = h.player;
    *h.world().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
    assert!(land_on_farmland(&mut h, 2.0).0, "in creative");
    *h.world().get_mut::<GameMode>(player).unwrap() = GameMode::Survival;
    set_access(h.world(), player, Access::custom(0));
    assert!(
        !land_on_farmland(&mut h, 2.0).0,
        "without the right to build"
    );
}

/// Sugar cane goes once the last water beside its ground is gone, at the next
/// change beside it.
#[test]
fn sugar_cane_needs_its_water() {
    let mut h = server();
    let ground = CELL - IVec3::Y;
    write_block(h.world(), ground, plain("minecraft:sand"), false);
    write_block(h.world(), ground + IVec3::X, *WATER, false);
    write_block(h.world(), CELL, plain("minecraft:reeds"), false);
    set_block(h.world(), CELL + IVec3::Z, *STONE, false);
    assert_eq!(name(&mut h, CELL), "minecraft:reeds");
    write_block(h.world(), ground + IVec3::X, *STONE, false);
    set_block(h.world(), CELL + IVec3::Z, *AIR, false);
    assert_eq!(name(&mut h, CELL), "minecraft:air");
}

/// An eyeblossom opens at night at a random tick, the one beside it follows, and
/// both close by day.
#[test]
fn eyeblossoms_open_at_night_and_take_the_others_along() {
    let mut h = server();
    let other = CELL + IVec3::X * 2;
    for at in [CELL, other] {
        let grass = plain("minecraft:grass_block");
        write_block(h.world(), at - IVec3::Y, grass, false);
        write_block(h.world(), at, plain("minecraft:closed_eyeblossom"), false);
    }
    for (time, before, after) in [(MIDNIGHT, "closed", "open"), (NOON, "open", "closed")] {
        let blossom = |which: &str| format!("minecraft:{which}_eyeblossom");
        h.world().resource_mut::<WorldTime>().ticks = time;
        assert_eq!(name(&mut h, CELL), blossom(before));
        let turned = |h: &mut Replay| name(h, CELL) == blossom(after);
        assert!(tick_until(&mut h, CELL, turned));
        assert_eq!(name(&mut h, other), blossom(before), "it takes a while");
        ticks(&mut h, 21);
        assert_eq!(name(&mut h, other), blossom(after));
    }
}

/// Water over a block of dripstone drips through the spike below it into a
/// cauldron, and makes the spike longer.
#[test]
fn dripstone_fills_a_cauldron_and_grows() {
    let mut h = server();
    let tip = |hanging: bool| {
        state(
            "minecraft:pointed_dripstone",
            &json!({"hanging": hanging, "dripstone_thickness": "tip"}),
        )
    };
    let root = CELL + IVec3::Y * 4;
    let hang = |h: &mut Replay, over: u32, ground: u32| {
        let block = plain("minecraft:dripstone_block");
        write_block(h.world(), root + IVec3::Y * 2, over, false);
        write_block(h.world(), root + IVec3::Y, block, false);
        write_block(h.world(), root, tip(true), false);
        for down in 1..=3 {
            write_block(h.world(), root - IVec3::Y * down, *AIR, false);
        }
        write_block(h.world(), CELL, ground, false);
    };
    let level = |h: &mut Replay| match value(h, CELL, "fill_level") {
        StateValue::Int(level) => level,
        other => panic!("{other:?}"),
    };
    let cauldron = plain("minecraft:cauldron");
    hang(&mut h, *AIR, cauldron);
    assert!(!tick_until(&mut h, root, |h| level(h) > 0), "it is dry");
    hang(&mut h, *WATER, cauldron);
    h.drain();
    assert!(tick_until(&mut h, root, |h| level(h) == 2), "two at a time");
    let falls = |packet: &jolyne::valentine::McpePacketData| {
        matches!(packet, jolyne::valentine::McpePacketData::LevelEventPacket(event)
            if event.event_id == 2028)
    };
    assert_eq!(h.drain().iter().filter(|packet| falls(packet)).count(), 1);
    assert!(tick_until(&mut h, root, |h| level(h) == 6));
    hang(&mut h, *LAVA, cauldron);
    assert!(tick_until(&mut h, root, |h| level(h) == 6));
    assert_eq!(
        value(&mut h, CELL, "cauldron_liquid"),
        StateValue::Str("lava")
    );

    hang(&mut h, *WATER, *STONE);
    write_block(h.world(), CELL + IVec3::Y, tip(false), false);
    let spike = "minecraft:pointed_dripstone";
    // The spike on the ground and the hanging one grow until they meet.
    let merged = |h: &mut Replay| {
        (1..=3).any(|up| {
            let at = CELL + IVec3::Y * up;
            name(h, at) == spike && value(h, at, "dripstone_thickness") == StateValue::Str("merge")
        })
    };
    assert!(tick_until(&mut h, root, merged));
}

/// Mud over a spike dries to clay.
#[test]
fn dripstone_dries_mud() {
    let mut h = server();
    let root = CELL + IVec3::Y * 2;
    write_block(h.world(), root + IVec3::Y, plain("minecraft:mud"), false);
    let tip = json!({"hanging": true, "dripstone_thickness": "tip"});
    let spike = state("minecraft:pointed_dripstone", &tip);
    write_block(h.world(), root, spike, false);
    let mut rng = Mix(7);
    for _ in 0..400 {
        dripstone::random_tick(h.world(), root, spike, &mut rng);
    }
    assert_eq!(name(&mut h, root + IVec3::Y), "minecraft:clay");
}

/// Potent sulfur knows the water above it and the heat below, and makes a player
/// in shallow water sick.
#[test]
fn potent_sulfur_follows_the_blocks_around_it() {
    let mut h = server();
    let feet = FEET.floor().as_ivec3();
    let sulfur = feet - IVec3::Y;
    let is = |h: &mut Replay| value(h, sulfur, "potent_sulfur_state");
    let block = plain("minecraft:potent_sulfur");
    // Walls keep the water where it is.
    for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
        write_block(h.world(), feet + side, *STONE, false);
    }
    set_block(h.world(), sulfur, block, false);
    ticks(&mut h, 2);
    assert_eq!(is(&mut h), StateValue::Str("dry"));
    assert!(place_source(h.world(), feet, LiquidKind::Water).is_some());
    ticks(&mut h, 2);
    assert_eq!(is(&mut h), StateValue::Str("wet"));
    let player = h.player;
    let effects = h.world().get::<Effects>(player).unwrap();
    assert!(effects.active.contains_key(&EffectType::NAUSEA));

    set_block(h.world(), sulfur - IVec3::Y, *LAVA, false);
    // Under water it looks once a second.
    ticks(&mut h, 21);
    assert_eq!(is(&mut h), StateValue::Str("continuous"));
    let magma = plain("minecraft:magma");
    set_block(h.world(), sulfur - IVec3::Y, magma, false);
    // It rests for at most 30 seconds, then erupts for at most two.
    let mut seen = std::collections::HashSet::new();
    for _ in 0..34 {
        ticks(&mut h, 20);
        if let StateValue::Str(state) = is(&mut h) {
            seen.insert(state);
        }
    }
    assert!(
        seen.contains("dormant") && seen.contains("erupting"),
        "{seen:?}"
    );
}

/// A geyser lifts an item and throws a player up as high as its water says, not what is
/// beside it, and stops under a roof.
#[test]
fn a_geyser_lifts_what_stands_in_it() {
    use crate::entity::components::{Position, Velocity};
    let mut h = server();
    let water = IVec3::new(3, -60, 0);
    let sulfur = water - IVec3::Y;
    for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
        write_block(h.world(), water + side, *STONE, false);
    }
    write_block(h.world(), sulfur - IVec3::Y, *LAVA, false);
    set_block(h.world(), sulfur, plain("minecraft:potent_sulfur"), false);
    assert!(place_source(h.world(), water, LiquidKind::Water).is_some());
    ticks(&mut h, 25);
    assert_eq!(
        value(&mut h, sulfur, "potent_sulfur_state"),
        StateValue::Str("continuous")
    );
    let speed = |h: &mut Replay, up: f64, across: f64| {
        let stack = crate::item::test_support::stack("minecraft:stone", 1);
        let feet = water.as_dvec3() + glam::DVec3::new(0.5 + across, up, 0.5);
        let item = crate::entity::spawn_item_drop(h.world(), feet, stack, None);
        let item = item.unwrap();
        h.world().get_mut::<Velocity>(item).unwrap().0 = glam::DVec3::ZERO;
        super::lift_by_geysers(h.world());
        let speed = h.world().get::<Velocity>(item).unwrap().0.y;
        h.world().despawn(item);
        speed
    };
    for (up, across, lifted) in [
        (0.1, 0.0, true),
        (4.5, 0.0, true),
        (5.5, 0.0, false),
        (2.0, 1.0, false),
    ] {
        assert_eq!(speed(&mut h, up, across) > 0.0, lifted, "{up} {across}");
    }
    // A player rises too.
    let player = h.player;
    let eye = water.as_dvec3() + glam::DVec3::new(0.5, 1.5 + crate::entity::PLAYER_EYE_HEIGHT, 0.5);
    h.world().get_mut::<Position>(player).unwrap().0 = eye;
    h.drain();
    let mut thrown = 0;
    for _ in 0..10 {
        h.world().get_mut::<Position>(player).unwrap().0 = eye;
        h.tick();
    }
    for packet in h.drain() {
        thrown += usize::from(matches!(packet,
            jolyne::valentine::McpePacketData::SetActorMotionPacket(push) if push.motion.y > 0.5));
    }
    assert_eq!(thrown, 1);
    // Under a roof it goes no higher.
    write_block(h.world(), water + IVec3::Y * 3, *STONE, false);
    ticks(&mut h, 21);
    assert!(speed(&mut h, 2.5, 0.0) > 0.0);
    assert_eq!(speed(&mut h, 4.5, 0.0), 0.0);
}

/// A dead sea pickle comes alive with water and dies again without.
#[test]
fn sea_pickles_live_in_water() {
    let mut h = server();
    let dead = state("minecraft:sea_pickle", &json!({"dead_bit": true}));
    set_block(h.world(), CELL, dead, false);
    ticks(&mut h, 2);
    assert_eq!(value(&mut h, CELL, "dead_bit"), StateValue::Byte(1));
    assert!(place_source(h.world(), CELL, LiquidKind::Water).is_some());
    ticks(&mut h, 2);
    assert_eq!(value(&mut h, CELL, "dead_bit"), StateValue::Byte(0));
    assert!(take_source(h.world(), CELL).is_some());
    ticks(&mut h, 2);
    assert_eq!(value(&mut h, CELL, "dead_bit"), StateValue::Byte(1));
}

/// Who may not run commands cannot break above a deny block, but above an allow
/// block on it; an operator can everywhere.
#[test]
fn deny_and_allow_blocks_rule_the_column_above_them() {
    use jolyne::valentine::types::EnumsPlayerPermissionLevel;
    let mut h = server();
    let at = IVec3::new(2, -58, 0);
    let breaks = |h: &mut Replay| {
        let glass = plain("minecraft:glass");
        write_block(h.world(), at, glass, false);
        let broken = ServerEvent::BlockBreak {
            entity: h.player,
            player_id: String::new(),
            position: at.into(),
            block_id: glass,
        };
        commit_block_event(h.world(), &broken);
        name(h, at) == "minecraft:air"
    };
    let ground = at - IVec3::Y * 3;
    write_block(h.world(), ground, plain("minecraft:deny"), false);
    assert!(breaks(&mut h), "an operator");
    let player = h.player;
    let member = Access {
        level: EnumsPlayerPermissionLevel::Member,
        abilities: MEMBER_ABILITIES,
    };
    set_access(h.world(), player, member);
    assert!(!breaks(&mut h));
    let allow = plain("minecraft:allow");
    write_block(h.world(), ground + IVec3::Y, allow, false);
    assert!(breaks(&mut h));
}

/// Above and below a border block only an operator breaks blocks, also over an allow
/// block; beside it everybody does.
#[test]
fn a_border_block_rules_its_whole_column() {
    use jolyne::valentine::types::EnumsPlayerPermissionLevel;
    let mut h = server();
    let border = IVec3::new(2, -57, 0);
    let breaks = |h: &mut Replay, at: IVec3| {
        let glass = plain("minecraft:glass");
        write_block(h.world(), at, glass, false);
        let broken = ServerEvent::BlockBreak {
            entity: h.player,
            player_id: String::new(),
            position: at.into(),
            block_id: glass,
        };
        commit_block_event(h.world(), &broken);
        name(h, at) == "minecraft:air"
    };
    write_block(h.world(), border, plain("minecraft:border_block"), false);
    let above = border + IVec3::Y * 2;
    write_block(h.world(), above - IVec3::Y, plain("minecraft:allow"), false);
    let below = border - IVec3::Y;
    assert!(
        breaks(&mut h, above) && breaks(&mut h, below),
        "an operator"
    );
    let player = h.player;
    let member = Access {
        level: EnumsPlayerPermissionLevel::Member,
        abilities: MEMBER_ABILITIES,
    };
    set_access(h.world(), player, member);
    assert!(!breaks(&mut h, above) && !breaks(&mut h, below));
    assert!(breaks(&mut h, below + IVec3::Z));
}

/// Where a member may not build, its click fills no block and sends no dragon egg away;
/// over an allow block it does. An egg goes into no such column either.
#[test]
fn clicks_change_nothing_in_a_guarded_column() {
    use jolyne::valentine::types::EnumsPlayerPermissionLevel;
    let member = Access {
        level: EnumsPlayerPermissionLevel::Member,
        abilities: MEMBER_ABILITIES,
    };
    let at = IVec3::new(2, -60, 0);
    for (block, item) in [
        ("minecraft:campfire", "minecraft:beef"),
        ("minecraft:composter", "minecraft:wheat_seeds"),
        ("minecraft:cauldron", "minecraft:water_bucket"),
        ("minecraft:decorated_pot", "minecraft:stone"),
        ("minecraft:flower_pot", "minecraft:poppy"),
    ] {
        for (guard, takes) in [
            ("minecraft:deny", false),
            ("minecraft:border_block", false),
            ("minecraft:allow", true),
        ] {
            let mut h = server();
            let player = h.player;
            set_access(h.world(), player, member);
            write_block(h.world(), at - IVec3::Y, plain(guard), false);
            h.set(at, block);
            let count = if item.ends_with("bucket") { 1 } else { 5 };
            let stack = crate::item::test_support::stack(item, count);
            h.put(0, stack.clone());
            h.select(0);
            click(&mut h, at);
            let left = h
                .world()
                .get::<crate::entity::components::MainInventory>(player)
                .and_then(|main| main.0.item(0).cloned())
                .unwrap();
            let same = left.item_id() == stack.item_id() && left.count == stack.count;
            assert_eq!(!same, takes, "{item} into {block} over {guard}");
        }
    }

    let guard = |h: &mut Replay, but: &dyn Fn(i32, i32) -> bool| {
        for (x, z) in (-14..=18).flat_map(|x| (-16..=16).map(move |z| (x, z))) {
            if !but(x, z) {
                write_block(
                    h.world(),
                    IVec3::new(x, -62, z),
                    plain("minecraft:deny"),
                    false,
                );
            }
        }
    };
    let mut h = server();
    let player = h.player;
    set_access(h.world(), player, member);
    guard(&mut h, &|_, _| false);
    write_block(h.world(), at, plain("minecraft:dragon_egg"), false);
    click(&mut h, at);
    assert_eq!(name(&mut h, at), "minecraft:dragon_egg", "it stays");
    // Only its own column is free: it can but go up in it.
    let mut h = server();
    let player = h.player;
    set_access(h.world(), player, member);
    guard(&mut h, &|x, z| (x, z) == (at.x, at.z));
    write_block(h.world(), at, plain("minecraft:dragon_egg"), false);
    click(&mut h, at);
    let eggs = (-14..=18)
        .flat_map(|x| (-60..=-52).flat_map(move |y| (-16..=16).map(move |z| IVec3::new(x, y, z))))
        .filter(|pos| {
            let block = h.world().block_at(*pos);
            block == Some(plain("minecraft:dragon_egg"))
        });
    let eggs: Vec<IVec3> = eggs.collect();
    assert_eq!(eggs.len(), 1, "{eggs:?}");
    assert_eq!((eggs[0].x, eggs[0].z), (at.x, at.z));
}

/// The player clicks the top of the block at `pos` with what it holds.
fn click(h: &mut Replay, pos: IVec3) {
    use jolyne::valentine::InventoryTransactionPacket;
    use jolyne::valentine::types::{
        BlockPos, EnumsItemUseInventoryTransactionActionType,
        InventoryTransactionPacketTransaction, ItemUseInventoryTransaction,
    };
    let use_item = ItemUseInventoryTransaction {
        action_type: EnumsItemUseInventoryTransactionActionType::Place,
        position: BlockPos {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        },
        face: 1,
        ..Default::default()
    };
    h.route(
        InventoryTransactionPacket {
            transaction: InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(
                Box::new(use_item),
            ),
            ..Default::default()
        }
        .into(),
    );
    h.tick();
}

/// Place `item` from the hand by an approved placement of `state` at `at`,
/// clicked on the top of `clicked`; whether anything was placed.
fn places(h: &mut Replay, item: &str, state: u32, clicked: IVec3, at: IVec3) -> bool {
    h.put(0, crate::item::test_support::stack(item, 1));
    h.select(0);
    let placed = ServerEvent::BlockPlace {
        entity: h.player,
        player_id: String::new(),
        position: at.into(),
        block_id: state,
        clicked: clicked.into(),
        face: 1,
    };
    commit_block_event(h.world(), &placed);
    // The block; a border block takes its shape from what is beside it.
    let registry = BlockRegistry::vanilla();
    let there = h
        .world()
        .block_at(at)
        .and_then(|there| registry.block_id(there));
    there == registry.block_id(state)
}

/// Allow, deny and border blocks are for an operator in creative mode, to place and
/// to break.
#[test]
fn only_an_operator_in_creative_handles_the_blocks_that_rule_building() {
    use jolyne::valentine::types::EnumsPlayerPermissionLevel;
    let mut h = server();
    let player = h.player;
    let operator = access_of(h.world(), player);
    assert_eq!(operator.level, EnumsPlayerPermissionLevel::Operator);
    let member = Access {
        level: EnumsPlayerPermissionLevel::Member,
        abilities: MEMBER_ABILITIES,
    };
    let at = IVec3::new(2, -60, 0);
    let air = plain("minecraft:air");
    for (access, mode, may) in [
        (member, GameMode::Survival, false),
        (member, GameMode::Creative, false),
        (operator, GameMode::Creative, true),
    ] {
        set_access(h.world(), player, access);
        *h.world().get_mut::<GameMode>(player).unwrap() = mode;
        for block in [
            "minecraft:allow",
            "minecraft:deny",
            "minecraft:border_block",
            "minecraft:command_block",
        ] {
            let state = plain(block);
            write_block(h.world(), at, air, false);
            assert_eq!(
                places(&mut h, block, state, at - IVec3::Y, at),
                may,
                "{block} placed in {mode:?}"
            );
            write_block(h.world(), at, state, false);
            let broken = ServerEvent::BlockBreak {
                entity: player,
                player_id: String::new(),
                position: at.into(),
                block_id: state,
            };
            commit_block_event(h.world(), &broken);
            let gone = h.world().block_at(at) == Some(air);
            assert_eq!(gone, may, "{block} broken in {mode:?}");
        }
    }
}

/// The head of a bed does not go over a deny block either.
#[test]
fn a_bed_does_not_reach_into_a_denied_column() {
    use jolyne::valentine::types::EnumsPlayerPermissionLevel;
    let mut h = server();
    let player = h.player;
    let member = Access {
        level: EnumsPlayerPermissionLevel::Member,
        abilities: MEMBER_ABILITIES,
    };
    set_access(h.world(), player, member);
    // `direction` 3: the head lies to the east of the foot.
    let bed = state("minecraft:bed", &json!({"direction": 3}));
    let foot = IVec3::new(2, -60, 0);
    let under_head = foot + IVec3::X - IVec3::Y;
    write_block(h.world(), under_head, plain("minecraft:deny"), false);
    assert!(!places(&mut h, "minecraft:bed", bed, foot - IVec3::Y, foot));
    write_block(h.world(), under_head, *STONE, false);
    assert!(places(&mut h, "minecraft:bed", bed, foot - IVec3::Y, foot));
}

/// A tall scaffold is made taller from its foot, however far its top is; other
/// blocks out of reach are refused.
#[test]
fn scaffolding_grows_past_the_reach_of_its_builder() {
    let mut h = server();
    let foot = IVec3::new(2, -60, 0);
    let scaffolding = plain("minecraft:scaffolding");
    for up in 0..12 {
        write_block(h.world(), foot + IVec3::Y * up, scaffolding, false);
    }
    let item = "minecraft:scaffolding";
    let top = foot + IVec3::Y * 12;
    let commit = |h: &mut Replay, face: u8, at: IVec3| {
        h.put(0, crate::item::test_support::stack(item, 4));
        h.select(0);
        let placed = ServerEvent::BlockPlace {
            entity: h.player,
            player_id: String::new(),
            position: at.into(),
            block_id: scaffolding,
            clicked: foot.into(),
            face,
        };
        commit_block_event(h.world(), &placed);
        name(h, at) == item
    };
    assert!(!commit(&mut h, 4, top + IVec3::Y), "not at the end of it");
    assert!(commit(&mut h, 4, top));
}

/// A pale moss carpet climbs the walls it is set between, two blocks high.
#[test]
fn a_pale_moss_carpet_climbs_a_wall() {
    let mut h = server();
    let carpet = plain("minecraft:pale_moss_carpet");
    for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
        for up in 0..2 {
            write_block(h.world(), CELL + side + IVec3::Y * up, *STONE, false);
        }
    }
    let above = CELL + IVec3::Y;
    // Each wall has even chance; a carpet that climbs none is set again.
    for _ in 0..64 {
        set_block(h.world(), CELL, carpet, false);
        crate::server::game::growth::moss_placed(h.world(), CELL);
        if name(&mut h, above) != "minecraft:air" {
            break;
        }
    }
    assert_eq!(name(&mut h, above), "minecraft:pale_moss_carpet");
    assert_eq!(value(&mut h, above, "upper_block_bit"), StateValue::Byte(1));
    let sides =
        ["north", "south", "west", "east"].map(|side| format!("pale_moss_carpet_side_{side}"));
    for side in sides {
        let climbs = value(&mut h, above, &side) != StateValue::Str("none");
        let foot = if climbs { "tall" } else { "short" };
        assert_eq!(value(&mut h, CELL, &side), StateValue::Str(foot), "{side}");
    }
}
