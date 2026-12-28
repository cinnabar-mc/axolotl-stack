//! Growth in a running server: random ticks of its loop, and the clicks of a
//! client.

use bevy_ecs::prelude::{Entity, With};
use glam::IVec3;
use jolyne::valentine::types::{
    BlockPos, EnumsHandSlot, EnumsItemUseInventoryTransactionActionType,
    InventoryTransactionPacketTransaction, ItemUseInventoryTransaction, Vec3,
};
use jolyne::valentine::{InventoryTransactionPacket, McpePacket, McpePacketData};
use rand::SeedableRng;
use rand::rngs::StdRng;
use unastar_data::game_rules::GameRuleValue;

#[cfg(feature = "java-data")]
use super::feed_until;
use super::{name, registry, state, tick_until, value};
use crate::entity::components::{DroppedItem, MainInventory};
#[cfg(feature = "java-data")]
use crate::entity::mob::constants::LEVEL_EVENT_PARTICLES_CROP_GROWTH;
use crate::entity::systems::BlockSource;
use crate::item::test_support::stack;
use crate::registry::block::StateValue;
use crate::server::game::block_update::support::can_place;
use crate::server::game::block_update::world_changed;
use crate::server::game::blocks::{layer_at, set_block, write_block};
use crate::server::game::capture_replay::Replay;
#[cfg(feature = "java-data")]
use crate::server::game::random_ticks::TREES_PER_TICK;
use crate::server::game::random_ticks::tests::Mix;
use crate::server::game::random_ticks::{Live, RandomTickRandom, random_tick};
use crate::server::game::types::block_network_ids;
use crate::world::rules::{GameRules, WorldTime};

/// On the replay's stone floor, in reach of the player.
const SPOT: IVec3 = IVec3::new(2, -60, 0);

const NOON: i64 = 6_000;
const MIDNIGHT: i64 = 18_000;

fn replay(tick_speed: i32) -> Replay {
    let mut h = Replay::new();
    let mut rules = h.world().resource_mut::<GameRules>();
    rules.do_mob_spawning = false;
    rules
        .set_value("randomtickspeed", GameRuleValue::Int(tick_speed))
        .expect("randomtickspeed is a game rule");
    h.world()
        .insert_resource(RandomTickRandom(StdRng::seed_from_u64(41)));
    h.world().resource_mut::<WorldTime>().ticks = NOON;
    h
}

/// Click the top of the block at `pos` with hotbar slot 0; what the server
/// sent in the ticks after it.
fn click(h: &mut Replay, pos: IVec3) -> Vec<McpePacketData> {
    h.drain();
    let transaction = ItemUseInventoryTransaction {
        action_type: EnumsItemUseInventoryTransactionActionType::Place,
        position: BlockPos {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        },
        face: 1,
        slot: 0,
        hand: EnumsHandSlot::Mainhand,
        click_position: Vec3 {
            x: 0.5,
            y: 0.5,
            z: 0.5,
        },
        ..Default::default()
    };
    h.route(McpePacket::from(InventoryTransactionPacket {
        transaction: InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(Box::new(
            transaction,
        )),
        ..Default::default()
    }));
    for _ in 0..4 {
        h.tick();
    }
    h.drain()
}

fn held(h: &mut Replay) -> u8 {
    let player = h.player;
    let inventory = h.world().get::<MainInventory>(player).unwrap();
    inventory.0.item(0).map_or(0, |stack| stack.count)
}

/// Whether `sent` changes the block at `pos` to `block`.
fn shows(h: &mut Replay, sent: &[McpePacketData], pos: IVec3, block: u32) -> bool {
    let wire = block_network_ids(h.world()).to_wire(block);
    let at = BlockPos {
        x: pos.x,
        y: pos.y,
        z: pos.z,
    };
    sent.iter().any(|packet| match packet {
        McpePacketData::UpdateBlockPacket(update) => {
            update.block_runtime_id == wire && update.block_position == at
        }
        McpePacketData::UpdateSubChunkBlocksPacket(batch) => batch
            .blocks_changed
            .blocks_changed_standards
            .iter()
            .any(|block| block.runtime_id == wire && block.pos == at),
        _ => false,
    })
}

/// An upright birch log.
#[cfg(feature = "java-data")]
fn trunk() -> u32 {
    state("birch_log", &[("pillar_axis", StateValue::Str("y"))])
}

/// The sounds in `sent`.
fn sounds(sent: &[McpePacketData]) -> Vec<String> {
    sent.iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) => Some((*sound.sound_event).to_owned()),
            _ => None,
        })
        .collect()
}

#[cfg(feature = "java-data")]
#[test]
fn a_planted_sapling_becomes_a_tree_by_itself() {
    let mut h = replay(4096);
    // The world's platform hides the sky here.
    h.set(SPOT - IVec3::Y + IVec3::X, "minecraft:glowstone");
    h.set(SPOT - IVec3::Y, "minecraft:dirt");
    h.set(SPOT, "minecraft:birch_sapling");
    for _ in 0..2000 {
        if name(h.world(), SPOT) != "birch_sapling" {
            break;
        }
        h.tick();
    }
    assert_eq!(name(h.world(), SPOT), "birch_log");
    assert_eq!(name(h.world(), SPOT + IVec3::Y), "birch_log");
    let sent = h.drain();
    assert!(
        shows(&mut h, &sent, SPOT, trunk()),
        "the player is not shown the trunk"
    );
}

/// Under the open sky plants grow by day, and at night only by a block's light,
/// as wheat does on BDS 1.26.51.
#[test]
fn plants_do_not_grow_by_the_night_sky() {
    let mut h = replay(0);
    // On the world's platform.
    let spot = IVec3::new(2, 16, 2);
    for (plant, soil) in [
        ("wheat", "minecraft:farmland"),
        ("melon_stem", "minecraft:farmland"),
        ("torchflower_crop", "minecraft:farmland"),
        ("pitcher_crop", "minecraft:farmland"),
        ("sweet_berry_bush", "minecraft:dirt"),
        ("birch_sapling", "minecraft:dirt"),
        ("bamboo_sapling", "minecraft:dirt"),
        ("bamboo", "minecraft:dirt"),
    ] {
        let planted = state(plant, &[]);
        let grown = |world: &Live<'_>| {
            world.block_at(spot) != Some(planted) || name(world, spot + IVec3::Y) != "air"
        };
        for (time, beside, grows) in [
            (MIDNIGHT, "minecraft:air", false),
            (NOON, "minecraft:air", true),
            (MIDNIGHT, "minecraft:glowstone", true),
        ] {
            h.world().resource_mut::<WorldTime>().ticks = time;
            h.set(spot + IVec3::Y, "minecraft:air");
            h.set(spot - IVec3::Y, soil);
            h.set(spot + IVec3::X, beside);
            set_block(h.world(), spot, planted, false);
            assert_eq!(
                tick_until(&mut Live(h.world()), spot, grown),
                grows,
                "{plant} at {time} beside {beside}"
            );
        }
    }
}

/// The night does not make open ground dark enough for mushrooms.
#[test]
fn mushrooms_do_not_spread_over_open_stone_at_night() {
    let mut h = replay(0);
    h.world().resource_mut::<WorldTime>().ticks = MIDNIGHT;
    let spot = IVec3::new(2, 16, 2);
    h.set(spot, "minecraft:brown_mushroom");
    tick_until(&mut Live(h.world()), spot, |_| false);
    let mushrooms = (-5..=5)
        .flat_map(|x: i32| (-5..=5).map(move |z: i32| spot + IVec3::new(x, 0, z)))
        .filter(|&at| name(h.world(), at) == "brown_mushroom")
        .count();
    assert_eq!(mushrooms, 1);
}

/// However many saplings are ready, a game tick tries a few trees only; the
/// other saplings stay and grow later.
#[cfg(feature = "java-data")]
#[test]
fn ready_saplings_take_turns_to_grow() {
    let mut h = replay(4096);
    let ready = state("birch_sapling", &[("age_bit", StateValue::Byte(1))]);
    // On the world's platform, under the sky, no crown over another sapling,
    // and all of it in the chunks a replay waits for.
    let spots: Vec<IVec3> = (0..64)
        .map(|i: i32| IVec3::new(i / 8 * 3 - 11, 16, i % 8 * 3 - 11))
        .collect();
    for &spot in &spots {
        h.set(spot - IVec3::Y, "minecraft:dirt");
        set_block(h.world(), spot, ready, false);
    }
    let mut left = spots.len();
    let mut most = 0;
    for _ in 0..2000 {
        if left == 0 {
            break;
        }
        h.tick();
        h.drain();
        let now = spots
            .iter()
            .filter(|&&spot| name(h.world(), spot) == "birch_sapling")
            .count();
        most = most.max(left - now);
        left = now;
    }
    assert_eq!(most, TREES_PER_TICK as usize, "trees in one game tick");
    for spot in spots {
        assert_eq!(name(h.world(), spot), "birch_log", "at {spot}");
    }
}

/// A cactus three tall stays while its top ages, which updates the cactus
/// below it, and while blocks beside it change; broken, it comes down from the
/// break upwards.
#[test]
fn a_tall_cactus_stays_until_it_is_broken() {
    let mut h = replay(0);
    let soil = SPOT - IVec3::Y;
    let column = [0, 1, 2, 3].map(|y: i32| SPOT + IVec3::Y * y);
    let whole = ["cactus", "cactus", "cactus", "cactus_flower"];
    let names = |h: &mut Replay| column.map(|at| name(h.world(), at));
    let dropped = |h: &mut Replay| {
        let mut items = h.world().query_filtered::<Entity, With<DroppedItem>>();
        items.iter(h.world()).count()
    };
    // The sand would fall without it.
    h.set(soil - IVec3::Y, "minecraft:stone");
    h.set(soil, "minecraft:sand");
    let cactus = registry().get_by_name("minecraft:cactus").unwrap();
    for &at in &column[..3] {
        assert!(can_place(h.world(), at, cactus, cactus.default_state_id));
        h.set(at, "minecraft:cactus");
    }
    let mut rng = Mix(31);
    let mut tick = |h: &mut Replay| {
        for _ in 0..2000 {
            for at in column {
                let state = h.world().block_at(at).expect("a loaded cell");
                random_tick(&mut Live(h.world()), at, state, &mut rng);
            }
        }
    };
    tick(&mut h);
    assert_eq!(names(&mut h)[..3], whole[..3], "while it ages");
    h.set(column[3], "minecraft:cactus_flower");
    tick(&mut h);
    for at in column {
        world_changed(h.world(), at + IVec3::X, false);
    }
    assert_eq!(names(&mut h), whole);
    assert_eq!(dropped(&mut h), 0);

    h.set(column[1], "minecraft:air");
    assert_eq!(names(&mut h), ["cactus", "air", "air", "air"]);
    assert_eq!(dropped(&mut h), 2, "a cactus and the flower");
    h.set(column[1], "minecraft:cactus");
    h.set(column[2], "minecraft:cactus");
    h.set(column[3], "minecraft:cactus_flower");
    h.set(soil, "minecraft:air");
    assert_eq!(names(&mut h), ["air"; 4]);
    assert_eq!(dropped(&mut h), 2 + 4);
}

/// Kelp that grows into flowing or falling water stands in a source there.
#[test]
fn kelp_makes_the_water_it_grows_into_a_source() {
    let water = |depth| state("water", &[("liquid_depth", StateValue::Int(depth))]);
    let above = SPOT + IVec3::Y;
    for depth in [1, 8] {
        let mut h = replay(0);
        for (pos, block) in [
            (SPOT, water(0)),
            (SPOT, state("kelp", &[])),
            (above, water(depth)),
        ] {
            write_block(h.world(), pos, block, false);
        }
        let grown = |world: &Live<'_>| name(world, above) == "kelp";
        assert!(tick_until(&mut Live(h.world()), SPOT, grown));
        assert_eq!(layer_at(h.world(), above), Some(water(0)), "depth {depth}");
    }
}

/// A trunk takes the place of a water source: the water that flowed from it
/// runs dry.
#[cfg(feature = "java-data")]
#[test]
fn water_beside_a_grown_tree_reacts() {
    let mut h = replay(0);
    let (source, flow) = (SPOT + IVec3::Y, SPOT + IVec3::Y + IVec3::X);
    let water = |depth| state("water", &[("liquid_depth", StateValue::Int(depth))]);
    h.set(SPOT - IVec3::Y, "minecraft:dirt");
    h.set(SPOT, "minecraft:birch_sapling");
    // Written without block updates, so the water rests until something
    // beside it changes.
    write_block(h.world(), source, water(0), false);
    write_block(h.world(), flow, water(1), false);
    let grown = |world: &Live<'_>| name(world, SPOT) == "birch_log";
    assert!(feed_until(&mut Live(h.world()), SPOT, grown).is_some());
    assert_eq!(name(h.world(), source), "birch_log");
    assert_eq!(h.world().block_at(flow), Some(water(1)));
    for _ in 0..100 {
        if name(h.world(), flow) == "air" {
            return;
        }
        h.tick();
    }
    panic!("the water still flows from the trunk");
}

/// Bone meal is used up by every click on a sapling, whether it grows or not,
/// until it is a tree the player sees.
#[cfg(feature = "java-data")]
#[test]
fn clicks_with_bone_meal_grow_a_sapling() {
    let mut h = replay(0);
    h.set(SPOT - IVec3::Y, "minecraft:dirt");
    h.set(SPOT, "minecraft:birch_sapling");
    h.put(0, stack("minecraft:bone_meal", 64));
    for clicks in 1..=60 {
        let sent = click(&mut h, SPOT);
        assert_eq!(held(&mut h), 64 - clicks);
        assert!(
            sounds(&sent)
                .iter()
                .any(|name| name == "item.bone_meal.use")
        );
        assert!(sent.iter().any(|packet| {
            matches!(packet, McpePacketData::LevelEventPacket(event)
                if event.event_id == LEVEL_EVENT_PARTICLES_CROP_GROWTH)
        }));
        if name(h.world(), SPOT) == "birch_log" {
            assert!(clicks >= 2, "a sapling grows in two steps");
            assert!(shows(&mut h, &sent, SPOT, trunk()));
            return;
        }
    }
    panic!("60 bone meal grew no tree");
}

#[test]
fn a_click_picks_sweet_and_glow_berries() {
    let ripe = state("sweet_berry_bush", &[("growth", StateValue::Int(3))]);
    let head = state(
        "cave_vines_head_with_berries",
        &[("growing_plant_age", StateValue::Int(7))],
    );
    let picked = state("sweet_berry_bush", &[("growth", StateValue::Int(1))]);
    let bare = state("cave_vines", &[("growing_plant_age", StateValue::Int(7))]);
    for (plant, left, sound) in [
        (ripe, picked, "block.sweet_berry_bush.pick"),
        (head, bare, "pick_berries.cave_vines"),
    ] {
        let mut h = replay(0);
        h.set(SPOT - IVec3::Y, "minecraft:dirt");
        h.set(SPOT + IVec3::Y, "minecraft:stone");
        set_block(h.world(), SPOT, plant, false);
        let sent = click(&mut h, SPOT);
        assert!(shows(&mut h, &sent, SPOT, left), "{sound}");
        assert!(sounds(&sent).iter().any(|name| name == sound), "{sound}");
        let drops = |sent: &[McpePacketData]| {
            sent.iter()
                .filter(|packet| matches!(packet, McpePacketData::AddItemActorPacket(_)))
                .count()
        };
        assert!(drops(&sent) > 0, "{sound}: no berries");
        // There is nothing left to pick.
        let sent = click(&mut h, SPOT);
        assert_eq!(drops(&sent), 0, "{sound}");
        assert!(sounds(&sent).iter().all(|name| name != sound));
    }
}

/// A bush with a stage left takes bone meal; a ripe one is picked with it.
#[test]
fn bone_meal_grows_a_bush_before_it_is_picked() {
    let mut h = replay(0);
    h.set(SPOT - IVec3::Y, "minecraft:dirt");
    let bush = state("sweet_berry_bush", &[("growth", StateValue::Int(2))]);
    set_block(h.world(), SPOT, bush, false);
    h.put(0, stack("minecraft:bone_meal", 5));
    click(&mut h, SPOT);
    assert_eq!(value(h.world(), SPOT, "growth"), StateValue::Int(3));
    assert_eq!(held(&mut h), 4);
    click(&mut h, SPOT);
    assert_eq!(value(h.world(), SPOT, "growth"), StateValue::Int(1));
    assert_eq!(held(&mut h), 4);
}
