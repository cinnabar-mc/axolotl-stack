//! What blocks of a pack do to the blocks, liquids and items around them, on a running
//! server: each component that says so, and a block without it beside.

use glam::IVec3;
use jolyne::valentine::McpePacketData;
use serde_json::{Value, json};

use super::block_update::support::{Face, holds};
use super::blocks::{set_block, write_block};
use super::capture_replay::Replay;
use super::mining::{MiningConditions, break_ticks};
use super::types::BlockRegistryResource;
use crate::entity::components::ContainerWindows;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::addons::Addons;
use crate::registry::addons::tests::{marble, pack};
use crate::registry::block::StateValue;
use crate::registry::collision::connected_state;

/// On the stone floor.
const AT: IVec3 = IVec3::new(2, -60, 0);

/// A server with `ours:plain` and, with `component`, `ours:own`; and their states.
fn server(component: &str, says: Value) -> (Replay, u32, u32) {
    let block = |name: &str| {
        let mut block = marble(false);
        block["minecraft:block"]["description"]["identifier"] = name.into();
        let components = block["minecraft:block"]["components"]
            .as_object_mut()
            .unwrap();
        components.remove("minecraft:loot");
        block
    };
    let mut own = block("ours:own");
    own["minecraft:block"]["components"][format!("minecraft:{component}")] = says;
    let documents = [
        ("blocks/a.json", block("ours:plain")),
        ("blocks/b.json", own),
    ];
    let addons = Addons::read(vec![pack("p", &documents)]);
    let mut h = Replay::with_addons(addons);
    let [plain, own] = ["ours:plain", "ours:own"].map(|name| {
        let blocks = &h.world().resource::<BlockRegistryResource>().0;
        blocks.default_state_id_by_name(name).expect(name)
    });
    (h, plain, own)
}

fn vanilla(name: &str) -> u32 {
    BlockRegistry::vanilla()
        .default_state_id_by_name(name)
        .expect(name)
}

fn name(h: &mut Replay, pos: IVec3) -> String {
    let state = h.world().block_at(pos).unwrap();
    let blocks = h.world().registry();
    blocks.get_by_runtime_id(state).unwrap().string_id.clone()
}

/// Whether the block at `pos` is water.
fn wet(h: &mut Replay, pos: IVec3) -> bool {
    let state = h.world().block_at(pos).unwrap();
    h.world().registry().liquid_state(state).is_some()
}

#[test]
fn water_does_to_a_packs_block_what_it_says() {
    let rule = |touch: &str| json!({"detection_rules": [{"on_liquid_touches": touch}]});
    for (touch, there, drops) in [
        ("blocking", "ours:own", 0),
        ("popped", "", 1),
        ("broken", "", 0),
        ("no_reaction", "ours:own", 0),
    ] {
        let (mut h, _, own) = server("liquid_detection", rule(touch));
        // A trench, so that the water has one way to go.
        for side in [IVec3::Z, IVec3::NEG_Z] {
            for x in -1..=2 {
                h.set(AT + side + IVec3::X * x, "minecraft:stone");
            }
        }
        h.set(AT + IVec3::X * 2, "minecraft:stone");
        h.set(AT - IVec3::X * 2, "minecraft:stone");
        write_block(h.world(), AT + IVec3::X, own, false);
        set_block(h.world(), AT - IVec3::X, vanilla("minecraft:water"), false);
        for _ in 0..30 {
            h.tick();
        }
        if there.is_empty() {
            assert!(wet(&mut h, AT + IVec3::X), "{touch}");
        } else {
            assert_eq!(name(&mut h, AT + IVec3::X), there, "{touch}");
        }
        let layer = super::blocks::layer_at(h.world(), AT + IVec3::X).unwrap();
        let filled = h.world().registry().liquid_state(layer).is_some();
        assert_eq!(filled, touch == "no_reaction", "{touch}");
        let world = h.world();
        let mut items = world.query::<&crate::entity::components::DroppedItem>();
        assert_eq!(items.iter(world).count(), drops, "{touch}");
    }
}

#[test]
fn a_packs_block_keeps_water_where_it_says_so() {
    let rule = json!({"detection_rules": [{"can_contain_liquid": true,
        "stops_liquid_flowing_from_direction": ["east", "south", "north"]}]});
    let (mut h, plain, own) = server("liquid_detection", rule);
    for (block, keeps) in [(plain, false), (own, true)] {
        set_block(h.world(), AT, vanilla("minecraft:water"), false);
        set_block(h.world(), AT, block, false);
        let layer = super::blocks::layer_at(h.world(), AT).unwrap();
        assert_eq!(h.world().registry().liquid_state(layer).is_some(), keeps);
    }
    // It leaves to the west alone, after 5 ticks; from there it goes on after 5 more.
    for _ in 0..8 {
        h.tick();
    }
    let sides = [IVec3::NEG_X, IVec3::X, IVec3::NEG_Z, IVec3::Z];
    let reached = sides.map(|side| wet(&mut h, AT + side));
    assert_eq!(reached, [true, false, false, false]);
}

#[test]
fn fences_meet_a_packs_block_where_it_lets_them() {
    let rule =
        |from: &str| json!({"accepts_connections_from": from, "enabled_directions": ["west"]});
    let meets = |h: &mut Replay, block: u32, fence: &str, side: IVec3, property: &str| {
        let blocks = h.world().registry();
        let state = blocks.default_state_id_by_name(fence).unwrap();
        // The fence stands on `side` of the block.
        let met = connected_state(blocks, side, state, |at| {
            Some(if at == IVec3::ZERO {
                block
            } else {
                vanilla("minecraft:air")
            })
        });
        blocks
            .get_by_runtime_id(met)
            .unwrap()
            .state_value(met, property)
            == Some(StateValue::Byte(1))
    };
    let (east, west) = ("minecraft:connection_east", "minecraft:connection_west");
    let (oak, pane) = ("minecraft:oak_fence", "minecraft:glass_pane");
    let (mut h, plain, own) = server("connection_rule", rule("all"));
    assert!(meets(&mut h, plain, oak, IVec3::NEG_X, east));
    assert!(meets(&mut h, plain, oak, IVec3::X, west));
    assert!(meets(&mut h, own, oak, IVec3::NEG_X, east));
    assert!(!meets(&mut h, own, oak, IVec3::X, west), "that side is off");
    assert!(meets(&mut h, own, pane, IVec3::NEG_X, east));
    let (mut h, _, own) = server("connection_rule", rule("only_fences"));
    assert!(meets(&mut h, own, oak, IVec3::NEG_X, east));
    for other in [pane, "minecraft:nether_brick_fence"] {
        assert!(!meets(&mut h, own, other, IVec3::NEG_X, east), "{other}");
    }
    let (mut h, _, own) = server("connection_rule", rule("none"));
    assert!(!meets(&mut h, own, oak, IVec3::NEG_X, east));
}

#[test]
fn a_packs_block_holds_as_its_support_says() {
    let (mut h, plain, own) = server("support", json!({"shape": "fence"}));
    let fence = vanilla("minecraft:oak_fence");
    let snow = Some("minecraft:snow_layer/down");
    let world = h.world();
    let held = |state| [Face::Up, Face::East].map(|face| holds(&*world, state, face, snow));
    assert_eq!(held(plain), held(vanilla("minecraft:stone")));
    assert_eq!(held(own), held(fence));
    assert_ne!(held(own), held(plain));
}

#[test]
fn rain_falls_through_a_packs_block_that_lets_it() {
    use crate::world::weather::sky::rain_height;
    for (behaviour, stops, snow) in [
        ("none", false, false),
        ("obstruct_rain", true, false),
        ("obstruct_rain_accumulate_snow", true, true),
    ] {
        let rule = json!({"precipitation_behavior": behaviour});
        let (mut h, _, own) = server("precipitation_interactions", rule);
        let high = AT + IVec3::Y * 4;
        write_block(h.world(), high, own, false);
        let height = rain_height(h.world(), AT.x, AT.z).unwrap();
        assert_eq!(height == high.y + 1, stops, "{behaviour}");
        let facts = unastar_data::added::of(own).unwrap().facts(own);
        assert_eq!(facts.rain.takes_snow(), snow, "{behaviour}");
    }
}

#[test]
fn a_note_block_plays_what_a_packs_block_says() {
    let sounds = json!({"up": "note.pling", "down": "note.zombie"});
    let (mut h, plain, own) = server("instrument_sound", sounds);
    let air = vanilla("minecraft:air");
    for (below, above, plays) in [
        (plain, air, Some(0)),
        (own, air, Some(15)),
        (plain, own, Some(20)),
        (own, plain, None),
    ] {
        write_block(h.world(), AT, below, false);
        h.set(AT + IVec3::Y, "minecraft:noteblock");
        write_block(h.world(), AT + IVec3::Y * 2, above, false);
        h.drain();
        super::utility::play_note_block(h.world(), AT + IVec3::Y);
        h.tick();
        let played = h.drain().into_iter().find_map(|packet| match packet {
            McpePacketData::BlockEventPacket(event) => Some(event.event_type),
            _ => None,
        });
        assert_eq!(played, plays);
    }
}

#[test]
fn a_chest_opens_under_a_packs_block_that_lets_it() {
    for (rule, opens) in [("always", false), ("never", true), ("shape", false)] {
        let (mut h, _, own) = server("chest_obstruction", json!({"obstruction_rule": rule}));
        h.set(AT, "minecraft:chest");
        write_block(h.world(), AT + IVec3::Y, own, false);
        let player = h.player;
        assert!(super::containers::open(h.world(), player, AT));
        let windows = h.world().get::<ContainerWindows>(player).unwrap();
        assert_eq!(windows.open_id().is_some(), opens, "{rule}");
    }
}

#[test]
fn an_item_mines_a_packs_block_as_fast_as_it_says() {
    let rule = json!({"seconds_to_destroy": 10, "item_specific_speeds": [
        {"item": {"tags": "q.any_tag('minecraft:is_pickaxe')"}, "destroy_speed": 2},
        {"item": "minecraft:stick", "destroy_speed": 0},
        {"item": "minecraft:apple", "destroy_speed": -5}]});
    let (mut h, _, own) = server("destructible_by_mining", rule);
    let ground = MiningConditions {
        on_ground: true,
        ..MiningConditions::default()
    };
    let block = h.world().registry().get_by_runtime_id(own).unwrap();
    let ticks = |tool: Option<&str>| {
        let tool = tool.map(|tool| crate::item::test_support::stack(tool, 1));
        break_ticks(block, tool.as_ref(), ground)
    };
    let hand = ticks(None);
    assert_eq!(ticks(Some("minecraft:diamond_pickaxe")) * 5, hand);
    assert_eq!(ticks(Some("minecraft:stick")), 1);
    assert_eq!(ticks(Some("minecraft:apple")), u32::MAX);
    assert_eq!(ticks(Some("minecraft:diamond_axe")), hand);
}

/// A sticky block takes what is beside it along, but no other sticky one of a pack.
#[test]
fn a_piston_moves_what_sticks_to_a_packs_block() {
    let (mut h, plain, own) = server(
        "movable",
        json!({"movement_type": "push_pull", "sticky": "same"}),
    );
    for (pushed, beside, moves) in [(plain, plain, false), (own, plain, true), (own, own, false)] {
        for x in -1..=3 {
            for y in 0..=1 {
                h.set(AT + IVec3::new(x, y, 0), "minecraft:air");
            }
        }
        let facing = super::redstone::kinds::piston_facing_value(Face::East);
        let piston = BlockRegistry::vanilla()
            .get_by_name("minecraft:piston")
            .unwrap();
        let piston = piston
            .with_state_value(
                piston.default_state_id,
                "facing_direction",
                StateValue::Int(facing),
            )
            .unwrap();
        write_block(h.world(), AT, piston, false);
        write_block(h.world(), AT + IVec3::X, pushed, false);
        write_block(h.world(), AT + IVec3::new(1, 1, 0), beside, false);
        let power = vanilla("minecraft:redstone_block");
        set_block(h.world(), AT - IVec3::X, power, false);
        for _ in 0..12 {
            h.tick();
        }
        let at = |h: &mut Replay, x, y| h.world().block_at(AT + IVec3::new(x, y, 0));
        assert_eq!(at(&mut h, 2, 0), Some(pushed));
        assert_eq!(at(&mut h, 2, 1) == Some(beside), moves);
    }
}
