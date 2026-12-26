//! Dispensers and droppers against the tick-by-tick BDS 1.26.51 recording
//! `testdata/bds-dispensers.json` (arrows, a water bucket and stone in a
//! dispenser, stone in a dropper with a chest in front), and the items a
//! dispenser must neither lose nor double.

use serde::Deserialize;

use super::*;
use crate::entity::EntityRandom;
use crate::entity::components::{ArmourInventory, Position, Velocity};
use crate::entity::projectile::ProjectileConfig;
use crate::server::game::blocks::{block_at, set_block};
use crate::server::game::liquids::place_source;

/// The block that fires in the recording and here.
const BDS_AT: DVec3 = DVec3::new(0.0, -60.0, 0.0);
const AT: IVec3 = IVec3::new(6, 64, 6);
const FRONT: IVec3 = IVec3::new(7, 64, 6);

#[derive(Deserialize)]
struct Recording {
    steps: Vec<Step>,
}

#[derive(Deserialize)]
struct Step {
    step: String,
    changes: Vec<Change>,
    #[serde(default)]
    actors: Vec<Actor>,
    #[serde(default)]
    sounds: Vec<Sound>,
    #[serde(default)]
    level_events: Vec<LevelEvent>,
}

#[derive(Deserialize)]
struct Change {
    tick: u64,
    cells: HashMap<String, String>,
}

#[derive(Deserialize)]
struct Actor {
    tick: u64,
    position: [f64; 3],
    velocity: [f64; 3],
}

#[derive(Deserialize)]
struct Sound {
    sound: String,
    position: [f64; 3],
    data: serde_json::Value,
}

#[derive(Deserialize)]
struct LevelEvent {
    event: i32,
    position: [f64; 3],
    data: i32,
}

fn step(name: &str) -> Step {
    let recording: Recording =
        serde_json::from_str(include_str!("../testdata/bds-dispensers.json")).unwrap();
    recording
        .steps
        .into_iter()
        .find(|step| step.step == name)
        .unwrap_or_else(|| panic!("no step {name}"))
}

impl Step {
    /// The tick `cell` first changed in.
    fn changed(&self, cell: &str) -> u64 {
        let change = self.changes.iter().find(|c| c.cells.contains_key(cell));
        change.unwrap_or_else(|| panic!("{cell} stays")).tick
    }
}

fn hundredths(at: DVec3) -> [i64; 3] {
    at.to_array().map(|v| (v * 100.0).round() as i64)
}

/// The clicks, launches and smoke of a firing block, relative to it: name or
/// event id, place and data.
type Effects = Vec<(String, [i64; 3], i64)>;

fn bds_effects(step: &Step) -> Effects {
    let air = i64::from(wire_id("minecraft:air"));
    let clicks = step
        .sounds
        .iter()
        .filter(|s| s.sound.starts_with("block.click"));
    let clicks = clicks.map(|sound| {
        let data = match &sound.data {
            serde_json::Value::String(block) if block == "minecraft:air" => air,
            data => data.as_i64().unwrap(),
        };
        (
            sound.sound.clone(),
            hundredths(DVec3::from(sound.position) - BDS_AT),
            data,
        )
    });
    let events = step.level_events.iter().map(|event| {
        let at = hundredths(DVec3::from(event.position) - BDS_AT);
        (event.event.to_string(), at, i64::from(event.data))
    });
    let mut out: Effects = events.chain(clicks).collect();
    out.sort();
    out
}

fn wire_id(block: &str) -> i32 {
    let state = BlockRegistry::vanilla()
        .default_state_id_by_name(block)
        .unwrap();
    crate::registry::block::BlockNetworkIds::Hashed.to_wire(state) as i32
}

fn our_effects(h: &mut Harness) -> Effects {
    let place = |p: &Vec3| {
        let at = DVec3::new(p.x.into(), p.y.into(), p.z.into());
        hundredths(at - AT.as_dvec3())
    };
    let mut out: Effects = h
        .packets()
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelEventPacket(event) if [1002, 2000].contains(&event.event_id) => {
                let id = event.event_id.to_string();
                Some((id, place(&event.position), i64::from(event.data)))
            }
            McpePacketData::LevelSoundEventPacket(sound)
                if sound.sound_event.starts_with("block.click") =>
            {
                let name = sound.sound_event.to_string();
                Some((name, place(&sound.position), i64::from(sound.data)))
            }
            _ => None,
        })
        .collect();
    out.sort();
    out
}

/// A `block` facing east at [`AT`] holding `items` from its first slot on.
fn loaded(h: &mut Harness, block: &str, items: &[(&str, u8)]) {
    h.world().insert_resource(EntityRandom::seeded(7));
    h.place(AT, block, &[("facing_direction", StateValue::Int(5))]);
    for (slot, (item, count)) in items.iter().enumerate() {
        let item = stack(item, *count).into_slot();
        assert!(command_set_container_slot(h.world(), AT, slot, item));
    }
    h.packets();
}

/// Power the block at [`AT`] once and let it fire.
fn fire(h: &mut Harness) {
    triggered(h.world(), AT);
    h.tick(4);
}

/// How many of `item` the container at `pos` holds, as saved.
fn count(h: &mut Harness, pos: IVec3, item: &str) -> u32 {
    let saved = h.saved(pos);
    let held = saved.items.slots().iter();
    held.filter(|stack| stack.item_id() == item && !stack.is_empty())
        .map(|stack| u32::from(stack.count))
        .sum()
}

fn arrows(h: &mut Harness) -> Vec<(DVec3, DVec3)> {
    let world = h.world();
    world
        .query_filtered::<(&Position, &Velocity), With<ProjectileConfig>>()
        .iter(world)
        .map(|(position, velocity)| (position.0, velocity.0))
        .collect()
}

#[test]
fn firing_sends_the_effects_bds_sent() {
    with_world(GameMode::Survival, |h| {
        loaded(h, "minecraft:dispenser", &[("minecraft:arrow", 3)]);
        fire(h);
        assert_eq!(our_effects(h), bds_effects(&step("arrow_lever_on")));
        assert_eq!(count(h, AT, "minecraft:arrow"), 2);

        loaded(h, "minecraft:dispenser", &[("minecraft:water_bucket", 1)]);
        fire(h);
        assert_eq!(our_effects(h), bds_effects(&step("water_bucket_lever_on")));
        assert_eq!(h.block_name(FRONT), "minecraft:water");
        assert_eq!(count(h, AT, "minecraft:bucket"), 1);
        fire(h);
        let again = step("water_bucket_lever_on_again");
        assert_eq!(our_effects(h), bds_effects(&again));
        assert_eq!(h.block_name(FRONT), "minecraft:air");
        assert_eq!(count(h, AT, "minecraft:water_bucket"), 1);

        loaded(h, "minecraft:dispenser", &[("minecraft:stone", 2)]);
        fire(h);
        let stone = step("stone_lever_on");
        assert_eq!(our_effects(h), bds_effects(&stone));
        assert_eq!(count(h, AT, "minecraft:stone"), 1);
        // BDS's stone after its first tick, taken back to where it began.
        let bds = &stone.actors[0];
        let began = DVec3::from(bds.position) - DVec3::from(bds.velocity) / 0.98 - BDS_AT;
        let world = h.world();
        let mut stones = world.query::<(&Position, &Velocity, &ItemEntityStack)>();
        let (position, velocity, item) = stones.single(world).expect("one stone");
        let ours = position.0 - AT.as_dvec3();
        assert!(ours.distance(began) < 0.005, "{ours} for {began}");
        assert_eq!((item.0.item_id(), item.0.count), ("minecraft:stone", 1));
        assert!((0.05..0.45).contains(&velocity.0.x), "{}", velocity.0);
    });
}

#[test]
fn a_dropper_feeds_a_container_without_a_sound() {
    with_world(GameMode::Survival, |h| {
        loaded(h, "minecraft:dropper", &[("minecraft:stone", 2)]);
        h.place(FRONT, "minecraft:chest", &[]);
        h.packets();
        fire(h);
        assert_eq!(our_effects(h), bds_effects(&step("dropper_lever_on")));
        assert_eq!(count(h, AT, "minecraft:stone"), 1);
        assert_eq!(count(h, FRONT, "minecraft:stone"), 1);

        // Full, or no place for this item: it stays in the dropper.
        for slot in 0..27 {
            let dirt = stack("minecraft:dirt", 64).into_slot();
            assert!(command_set_container_slot(h.world(), FRONT, slot, dirt));
        }
        fire(h);
        assert_eq!(count(h, AT, "minecraft:stone"), 1);
        loaded(h, "minecraft:dropper", &[("minecraft:red_shulker_box", 1)]);
        h.place(FRONT, "minecraft:undyed_shulker_box", &[]);
        fire(h);
        assert_eq!(count(h, AT, "minecraft:red_shulker_box"), 1);
        assert!(h.saved(FRONT).items.is_empty());
        assert_eq!(lying(h.world(), "minecraft:stone"), 0);
    });
}

/// 23 arrows BDS shot out of a dispenser facing east
/// (`mob/ai/testdata/bds-1.26.51-enderman.json`) and 400 of ours: the same
/// mean speed and spread on each axis, within three standard errors.
#[test]
fn arrows_scatter_as_bds_scattered_them() {
    #[derive(Deserialize)]
    struct Enderman {
        items: Vec<Item>,
    }
    #[derive(Deserialize)]
    struct Item {
        #[serde(default)]
        setup: Vec<String>,
        #[serde(default)]
        events: Vec<serde_json::Value>,
    }
    let recorded: Enderman = serde_json::from_str(include_str!(
        "../../../../entity/mob/ai/testdata/bds-1.26.51-enderman.json"
    ))
    .unwrap();
    let mut bds = Vec::new();
    for item in recorded.items {
        if !item.setup.iter().any(|line| line.contains("dispenser")) {
            continue;
        }
        for event in &item.events {
            if event["type"] == "minecraft:arrow" && event["velocity"].is_array() {
                let seen: [f64; 3] = serde_json::from_value(event["velocity"].clone()).unwrap();
                // Before the first tick's drag and gravity.
                bds.push((DVec3::from(seen) + DVec3::Y * 0.05) / 0.99);
            }
        }
    }
    assert_eq!(bds.len(), 23);
    let spread = |shots: &[DVec3]| {
        let n = shots.len() as f64;
        let mean = shots.iter().sum::<DVec3>() / n;
        let square = shots.iter().map(|v| (*v - mean) * (*v - mean));
        (
            mean,
            (square.sum::<DVec3>() / (n - 1.0))
                .to_array()
                .map(f64::sqrt),
        )
    };
    let (bds_mean, bds_deviation) = spread(&bds);
    with_world(GameMode::Survival, move |h| {
        loaded(h, "minecraft:dispenser", &[]);
        for slot in 0..9 {
            let arrows = stack("minecraft:arrow", 64).into_slot();
            assert!(command_set_container_slot(h.world(), AT, slot, arrows));
        }
        for _ in 0..400 {
            fire(h);
        }
        let shots = arrows(h);
        assert_eq!(shots.len(), 400);
        assert_eq!(count(h, AT, "minecraft:arrow"), 9 * 64 - 400);
        let start = DVec3::new(1.2, 0.3, 0.5) + AT.as_dvec3();
        assert!(shots.iter().all(|(at, _)| at.distance(start) < 1e-9));
        let velocities: Vec<DVec3> = shots.iter().map(|(_, velocity)| *velocity).collect();
        let (mean, deviation) = spread(&velocities);
        for axis in 0..3 {
            let error = bds_deviation[axis] / 23f64.sqrt();
            assert!(
                (mean[axis] - bds_mean[axis]).abs() < 3.0 * error,
                "{mean} {bds_mean}"
            );
            // The standard error of a standard deviation is about s / √(2n).
            let error = bds_deviation[axis] / 46f64.sqrt();
            let off = (deviation[axis] - bds_deviation[axis]).abs();
            assert!(off < 3.0 * error, "{deviation:?} {bds_deviation:?}");
        }
    });
}

/// A dispenser's bone meal grows what a player's does.
#[test]
fn bone_meal_from_a_dispenser_grows_a_bush() {
    with_world(GameMode::Survival, |h| {
        loaded(h, "minecraft:dispenser", &[("minecraft:bone_meal", 1)]);
        h.place(FRONT - IVec3::Y, "minecraft:dirt", &[]);
        h.place(FRONT, "minecraft:sweet_berry_bush", &[]);
        fire(h);
        let grown = h.state(
            "minecraft:sweet_berry_bush",
            &[("growth", StateValue::Int(1))],
        );
        assert_eq!(block_at(h.world(), FRONT.into()), Some(grown));
        assert_eq!(count(h, AT, "minecraft:bone_meal"), 0);
    });
}

/// A dispenser bottles and shears a hive full of honey; without honey the
/// bottle pops out.
#[test]
fn a_dispenser_takes_the_honey_of_a_hive() {
    with_world(GameMode::Survival, |h| {
        let full = [("honey_level", StateValue::Int(5))];
        let empty = h.state("minecraft:beehive", &[]);
        loaded(h, "minecraft:dispenser", &[("minecraft:glass_bottle", 3)]);
        h.place(FRONT, "minecraft:beehive", &full);
        fire(h);
        assert_eq!(block_at(h.world(), FRONT.into()), Some(empty));
        assert_eq!(count(h, AT, "minecraft:glass_bottle"), 2);
        assert_eq!(count(h, AT, "minecraft:honey_bottle"), 1);

        loaded(h, "minecraft:dispenser", &[("minecraft:glass_bottle", 1)]);
        fire(h);
        assert_eq!(count(h, AT, "minecraft:glass_bottle"), 0);
        assert_eq!(lying(h.world(), "minecraft:glass_bottle"), 1);

        loaded(h, "minecraft:dispenser", &[("minecraft:shears", 1)]);
        h.place(FRONT, "minecraft:beehive", &full);
        fire(h);
        assert_eq!(block_at(h.world(), FRONT.into()), Some(empty));
        assert_eq!(lying(h.world(), "minecraft:honeycomb"), 3);
        assert_eq!(count(h, AT, "minecraft:shears"), 1);
    });
}

#[test]
fn buckets_armour_and_tools_act_or_stay() {
    with_world(GameMode::Survival, |h| {
        // A stack of buckets with no room for the full one: it pops out.
        loaded(h, "minecraft:dispenser", &[("minecraft:bucket", 16); 9]);
        assert!(
            place_source(h.world(), FRONT, crate::registry::block::LiquidKind::Water).is_some()
        );
        fire(h);
        assert_eq!(count(h, AT, "minecraft:bucket"), 143);
        assert_eq!(count(h, AT, "minecraft:water_bucket"), 0);
        assert_eq!(lying(h.world(), "minecraft:water_bucket"), 1);

        // Bone meal on stone and flint and steel at a wall do nothing.
        let wall = h.state("minecraft:stone", &[]);
        set_block(h.world(), FRONT, wall, false);
        for item in ["minecraft:bone_meal", "minecraft:flint_and_steel"] {
            loaded(h, "minecraft:dispenser", &[(item, 1)]);
            fire(h);
            assert_eq!(count(h, AT, item), 1, "{item}");
            assert_eq!(our_effects(h)[0].0, "block.click.fail", "{item}");
        }
        assert_eq!(h.block_name(FRONT), "minecraft:stone");

        // A helmet goes on the player in front, the next one falls.
        let air = h.state("minecraft:air", &[]);
        set_block(h.world(), FRONT, air, false);
        let player = h.player;
        let eye = FRONT.as_dvec3() + DVec3::new(0.5, crate::entity::PLAYER_EYE_HEIGHT, 0.5);
        h.world().get_mut::<Position>(player).unwrap().0 = eye;
        loaded(h, "minecraft:dispenser", &[("minecraft:iron_helmet", 1); 2]);
        fire(h);
        let armour = h.world().get::<ArmourInventory>(player).unwrap();
        assert_eq!(armour.helmet().item_id(), "minecraft:iron_helmet");
        assert_eq!(count(h, AT, "minecraft:iron_helmet"), 1);
        fire(h);
        assert_eq!(count(h, AT, "minecraft:iron_helmet"), 0);
        assert_eq!(lying(h.world(), "minecraft:iron_helmet"), 1);

        // Nothing left: only the failing click.
        h.packets();
        fire(h);
        let effects = our_effects(h);
        assert_eq!(effects.len(), 1);
        assert_eq!(effects[0].0, "block.click.fail");
    });
}

/// A lingering potion, a wind charge and a firework rocket fly as their
/// actors, with what makes each of them work.
#[test]
fn potions_charges_and_rockets_fly_as_their_actors() {
    use crate::entity::definition::flags::ActorFlags;
    use crate::entity::mob::MobKind;
    with_world(GameMode::Survival, |h| {
        let fired = |h: &mut Harness, item: &str, actor: &str| {
            loaded(h, "minecraft:dispenser", &[(item, 1)]);
            fire(h);
            assert_eq!(count(h, AT, item), 0, "{item}");
            assert!(our_effects(h).iter().any(|(name, ..)| name == "1002"));
            let world = h.world();
            let actor = world
                .query::<(Entity, &MobKind)>()
                .iter(world)
                .find(|(_, kind)| kind.0.identifier.as_ref() == actor)
                .map(|(shot, _)| shot);
            actor.unwrap_or_else(|| panic!("{item} did not fly"))
        };
        let potion = fired(
            h,
            "minecraft:lingering_potion",
            "minecraft:lingering_potion",
        );
        let flags = h.world().get::<ActorFlags>(potion).unwrap();
        assert!(
            flags
                .get(jolyne::valentine::actor_flags::LINGERING)
                .unwrap()
        );

        // As fast as from a hand, and not lowered as from one.
        let charge = fired(
            h,
            "minecraft:wind_charge",
            "minecraft:wind_charge_projectile",
        );
        let speed = h.world().get::<Velocity>(charge).unwrap().0;
        assert!((2.1..2.4).contains(&speed.length()), "{speed}");
        let at = h.world().get::<Position>(charge).unwrap().0 - AT.as_dvec3();
        assert!(at.x > 1.15 && at.y > 0.25, "{at}");

        let rocket = fired(h, "minecraft:firework_rocket", "minecraft:fireworks_rocket");
        let at = h.world().get::<Position>(rocket).unwrap().0 - AT.as_dvec3();
        assert!((1.1..1.2).contains(&at.x) && at.y >= 0.5, "{at}");
    });
}

/// Above and below the world there is nothing to fill, empty or light.
#[test]
fn a_dispenser_at_the_edge_of_the_world_spends_nothing_on_nothing() {
    with_world(GameMode::Survival, |h| {
        let fire_at = |h: &mut Harness, y: i32, facing: i32, item: &str| {
            let at = IVec3::new(6, y, 6);
            h.world().insert_resource(EntityRandom::seeded(7));
            h.place(
                at,
                "minecraft:dispenser",
                &[("facing_direction", StateValue::Int(facing))],
            );
            let item = stack(item, 1).into_slot();
            assert!(command_set_container_slot(h.world(), at, 0, item));
            h.packets();
            triggered(h.world(), at);
            h.tick(4);
            let left = h.saved(at).items.item(0).unwrap().clone();
            let blocks = h.packets().into_iter().filter_map(|packet| match packet {
                McpePacketData::UpdateBlockPacket(update) => Some(update.block_position.y),
                _ => None,
            });
            (left, blocks.collect::<Vec<_>>())
        };
        for (y, facing) in [(319, 1), (-64, 0)] {
            for item in [
                "minecraft:water_bucket",
                "minecraft:lava_bucket",
                "minecraft:bucket",
            ] {
                let before = lying(h.world(), item);
                let (left, blocks) = fire_at(h, y, facing, item);
                assert!(left.is_empty(), "{item} pops out, {left:?} is left");
                assert_eq!(lying(h.world(), item), before + 1, "{item} at {y}");
                assert!(blocks.is_empty(), "{item} at {y}: {blocks:?}");
            }
            let (left, blocks) = fire_at(h, y, facing, "minecraft:flint_and_steel");
            assert_eq!(left.count, 1);
            assert_eq!(crate::item::enchant::durability_damage(&left), 0, "unworn");
            assert!(blocks.is_empty(), "fire at {y}: {blocks:?}");
        }
    });
}

/// A running server without players: power reaches the block through the
/// circuit.
fn powered_world(test: impl FnOnce(&mut crate::GameServer) + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            let mut server = crate::GameServer::with_config(crate::ServerConfig {
                world: crate::world::WorldConfig::void_spawn_platform(1),
                ..Default::default()
            });
            let world = server.ecs.world_mut();
            let mut column = Chunk::new(0, 0);
            for x in 0..16 {
                for z in 0..16 {
                    column.set_block(x, 63, z, *crate::world::chunk::blocks::STONE);
                }
            }
            let chunk = world.spawn(ChunkData::new(column)).id();
            world
                .resource_mut::<ChunkManager>()
                .insert(ChunkPosition::new(0, 0), chunk);
            // The circuit hears of changes from its first tick on.
            server.tick();
            test(&mut server);
        })
        .unwrap()
        .join()
        .unwrap();
}

fn named(name: &str, facing: Option<i32>) -> u32 {
    let entry = BlockRegistry::vanilla().get_by_name(name).unwrap();
    let state = entry.default_state_id;
    facing.map_or(state, |facing| {
        entry
            .with_state_value(state, "facing_direction", StateValue::Int(facing))
            .unwrap()
    })
}

fn name_at(world: &World, pos: IVec3) -> String {
    let state = block_at(world, pos.into()).unwrap();
    let entry = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
    entry.string_id.clone()
}

/// Tick until `done`, and how many ticks that took.
fn ticks_until(server: &mut crate::GameServer, done: impl Fn(&World) -> bool) -> u64 {
    for ticks in 0..40 {
        if done(server.ecs.world()) {
            return ticks;
        }
        server.tick();
    }
    panic!("never happened");
}

#[test]
fn a_powered_dispenser_fires_once_as_many_ticks_after_its_trigger_as_on_bds() {
    let recorded = step("water_bucket_lever_on");
    let delay = recorded.changed("front") - recorded.changed("dispenser");
    let stone = step("stone_lever_on");
    assert_eq!(stone.actors[0].tick - stone.changed("dispenser"), delay);
    powered_world(move |server| {
        let power = AT + IVec3::Z;
        let world = server.ecs.world_mut();
        set_block(world, AT, named("minecraft:dispenser", Some(5)), false);
        placed(world, AT, None);
        let bucket = stack("minecraft:water_bucket", 1).into_slot();
        assert!(command_set_container_slot(world, AT, 4, bucket));
        let lit =
            |world: &World| state_value(world, AT, "triggered_bit") == Some(StateValue::Byte(1));
        let holds = |server: &mut crate::GameServer| {
            let slots = command_container_slots(server.ecs.world_mut(), AT).unwrap();
            slots[4].item_id().to_owned()
        };
        // Water out, water back in: the second pulse fires again.
        for (front, left) in [
            ("minecraft:water", "minecraft:bucket"),
            ("minecraft:air", "minecraft:water_bucket"),
        ] {
            let world = server.ecs.world_mut();
            set_block(world, power, named("minecraft:redstone_block", None), false);
            ticks_until(server, lit);
            let took = ticks_until(server, |world| name_at(world, FRONT) == front);
            assert_eq!(took, delay);
            for _ in 0..12 {
                server.tick();
                assert_eq!(holds(server), left, "powered, it fires no more");
            }
            let world = server.ecs.world_mut();
            set_block(world, power, *crate::world::chunk::blocks::AIR, false);
            ticks_until(server, |world| !lit(world));
        }
    });
}

/// A piston moves the containers it can move with everything in them.
#[test]
fn pistons_move_the_new_containers_with_their_items() {
    for block in [
        "minecraft:brewing_stand",
        "minecraft:dispenser",
        "minecraft:dropper",
        "minecraft:waxed_exposed_copper_chest",
    ] {
        powered_world(move |server| {
            let world = server.ecs.world_mut();
            // A piston's `facing_direction` 4 is east.
            set_block(world, AT, named("minecraft:piston", Some(4)), false);
            set_block(world, FRONT, named(block, None), false);
            placed(world, FRONT, None);
            let powder = stack("minecraft:blaze_powder", 30).into_slot();
            assert!(command_set_container_slot(world, FRONT, 4, powder));
            let power = AT - IVec3::X;
            set_block(world, power, named("minecraft:redstone_block", None), false);
            let to = FRONT + IVec3::X;
            ticks_until(server, |world| name_at(world, to) == block);
            let slots = command_container_slots(server.ecs.world_mut(), to).expect(block);
            assert_eq!(slots[4].count, 30, "{block}");
            assert_eq!(lying(server.ecs.world_mut(), "minecraft:blaze_powder"), 0);
        });
    }
}

/// A wither skeleton skull goes onto a wither's body in front, and the last one
/// builds it; anywhere else it stays an item.
#[test]
fn a_dispenser_puts_skulls_on_a_withers_body() {
    use crate::entity::mob::boss::wither::Growing;
    let skull = "minecraft:wither_skeleton_skull";
    with_world(GameMode::Survival, move |h| {
        *h.world().resource_mut::<crate::world::rules::Difficulty>() =
            crate::world::rules::Difficulty::Easy;
        loaded(h, "minecraft:dispenser", &[(skull, 3)]);
        fire(h);
        assert_eq!(lying(h.world(), skull), 1, "no body: it pops out");
        assert_eq!(h.block_name(FRONT), "minecraft:air");

        // The body stands across the dispenser's way, one skull short twice.
        let chest = FRONT - IVec3::Y;
        for side in [IVec3::ZERO, IVec3::Z, IVec3::NEG_Z] {
            h.place(chest + side, "minecraft:soul_sand", &[]);
            h.place(chest + side - IVec3::Y, "minecraft:air", &[]);
        }
        h.place(chest - IVec3::Y, "minecraft:soul_sand", &[]);
        h.place(FRONT + IVec3::Z, skull, &[]);
        fire(h);
        assert_eq!(h.block_name(FRONT), skull, "the first skull waits");
        assert_eq!(count(h, AT, skull), 1);

        h.place(FRONT, "minecraft:air", &[]);
        h.place(FRONT + IVec3::NEG_Z, skull, &[]);
        fire(h);
        assert_eq!(h.block_name(FRONT), "minecraft:air", "it built the wither");
        assert_eq!(count(h, AT, skull), 0);
        let world = h.world();
        let withers = world.query::<&Growing>().iter(world).count();
        assert_eq!(withers, 1);
    });
}

/// Every actor that came from a definition: its type and where it is.
fn spawned(h: &mut Harness) -> Vec<(String, DVec3)> {
    let world = h.world();
    world
        .query::<(&crate::entity::mob::MobKind, &Position)>()
        .iter(world)
        .map(|(kind, position)| (kind.0.identifier.to_string(), position.0))
        .collect()
}

/// A minecart goes on a rail and a boat on water; anywhere else they pop out
/// as the item they are. Either way one is used and one is there.
#[test]
fn a_dispenser_sets_vehicles_down_or_drops_them() {
    let lying_item = |h: &mut Harness, item: &str| lying(h.world(), item);
    for (item, actor) in [
        ("minecraft:minecart", "minecraft:minecart"),
        ("minecraft:chest_minecart", "minecraft:chest_minecart"),
        ("minecraft:hopper_minecart", "minecraft:hopper_minecart"),
        ("minecraft:spruce_boat", "minecraft:boat"),
        ("minecraft:birch_chest_boat", "minecraft:chest_boat"),
    ] {
        with_world(GameMode::Survival, move |h| {
            loaded(h, "minecraft:dispenser", &[(item, 1)]);
            fire(h);
            assert!(spawned(h).is_empty(), "{item} on nothing");
            assert_eq!(lying_item(h, item), 1);
            assert_eq!(count(h, AT, item), 0);
        });
        with_world(GameMode::Survival, move |h| {
            if actor.ends_with("boat") {
                let water = crate::registry::block::LiquidKind::Water;
                assert!(place_source(h.world(), FRONT, water).is_some());
            } else {
                let east_west = [("rail_direction", StateValue::Int(1))];
                h.place(FRONT, "minecraft:rail", &east_west);
            }
            loaded(h, "minecraft:dispenser", &[(item, 1)]);
            fire(h);
            let there = spawned(h);
            assert_eq!(there.len(), 1, "{item}: {there:?}");
            assert_eq!(there[0].0, actor);
            let off = there[0].1 - (FRONT.as_dvec3() + DVec3::splat(0.5));
            assert!(off.abs().max_element() < 1.0, "{item} at {}", there[0].1);
            assert_eq!(lying_item(h, item), 0);
            assert_eq!(count(h, AT, item), 0);
        });
    }
}

/// A dispenser sets an armor stand down, puts armour on it, one piece, and
/// drops what has no place there.
#[test]
fn a_dispenser_sets_an_armor_stand_down_and_dresses_it() {
    use crate::entity::mob::gear::{GearSlot, MobEquipment};
    const STAND: &str = "minecraft:armor_stand";
    const HELMET: &str = "minecraft:iron_helmet";
    with_world(GameMode::Survival, |h| {
        loaded(h, "minecraft:dispenser", &[(STAND, 1)]);
        fire(h);
        let there = spawned(h);
        assert_eq!(there.len(), 1);
        assert_eq!(there[0].0, STAND);
        let middle = FRONT.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
        assert!(there[0].1.distance(middle) < 1e-6, "{}", there[0].1);
        assert_eq!(lying(h.world(), STAND), 0);
        // The second helmet and the second stand find no room.
        for (item, on_the_ground) in [(HELMET, 0), (HELMET, 1), (STAND, 1)] {
            let one = stack(item, 1).into_slot();
            assert!(command_set_container_slot(h.world(), AT, 0, one));
            fire(h);
            assert_eq!(lying(h.world(), item), on_the_ground, "{item}");
            assert_eq!(count(h, AT, item), 0);
        }
        assert_eq!(spawned(h).len(), 1);
        let world = h.world();
        let mut worn = world.query::<&MobEquipment>();
        let helmets: Vec<&str> = worn
            .iter(world)
            .map(|equipment| equipment.get(GearSlot::Head).item_id())
            .collect();
        assert_eq!(helmets, [HELMET]);
    });
}

/// Eggs, buckets with a fish, honeycomb, glass bottles, fire charges and flint
/// and steel act on the block in front as a player's would; what cannot act
/// pops out, and no item is lost or made.
#[test]
fn dispensed_items_act_on_the_block_in_front() {
    with_world(GameMode::Survival, |h| {
        loaded(h, "minecraft:dispenser", &[("minecraft:cow_spawn_egg", 2)]);
        fire(h);
        assert_eq!(count(h, AT, "minecraft:cow_spawn_egg"), 1);
        let cows = spawned(h);
        assert!(
            cows.iter().any(|(actor, _)| actor == "minecraft:cow"),
            "{cows:?}"
        );

        loaded(h, "minecraft:dispenser", &[("minecraft:cod_bucket", 1)]);
        fire(h);
        assert_eq!(h.block_name(FRONT), "minecraft:water");
        assert_eq!(count(h, AT, "minecraft:cod_bucket"), 0);
        assert_eq!(count(h, AT, "minecraft:bucket"), 1);

        // The water it left fills a bottle.
        loaded(h, "minecraft:dispenser", &[("minecraft:glass_bottle", 2)]);
        fire(h);
        assert_eq!(count(h, AT, "minecraft:glass_bottle"), 1);
        assert_eq!(count(h, AT, "minecraft:potion"), 1);

        let copper = h.state("minecraft:copper_block", &[]);
        set_block(h.world(), FRONT, copper, false);
        loaded(h, "minecraft:dispenser", &[("minecraft:honeycomb", 2)]);
        fire(h);
        assert_eq!(h.block_name(FRONT), "minecraft:waxed_copper");
        assert_eq!(count(h, AT, "minecraft:honeycomb"), 1);
        fire(h);
        assert_eq!(count(h, AT, "minecraft:honeycomb"), 0);
        assert_eq!(lying(h.world(), "minecraft:honeycomb"), 1);

        let out = h.state(
            "minecraft:campfire",
            &[("extinguished", StateValue::Byte(1))],
        );
        set_block(h.world(), FRONT, out, false);
        loaded(
            h,
            "minecraft:dispenser",
            &[("minecraft:flint_and_steel", 1)],
        );
        fire(h);
        let lit = h.state(
            "minecraft:campfire",
            &[("extinguished", StateValue::Byte(0))],
        );
        assert_eq!(block_at(h.world(), FRONT.into()), Some(lit));

        let air = h.state("minecraft:air", &[]);
        set_block(h.world(), FRONT, air, false);
        loaded(h, "minecraft:dispenser", &[("minecraft:fire_charge", 1)]);
        fire(h);
        assert_eq!(count(h, AT, "minecraft:fire_charge"), 0);
        assert!(
            spawned(h)
                .iter()
                .any(|(actor, _)| actor == "minecraft:small_fireball")
        );
    });
}

/// Each bucket with a mob in it is emptied into the block in front: its mob, and its
/// water, which only the sulfur cube's has not.
#[test]
fn a_dispenser_empties_every_bucket_with_a_mob() {
    for (bucket, mob) in [
        ("salmon", "salmon"),
        ("tropical_fish", "tropicalfish"),
        ("pufferfish", "pufferfish"),
        ("tadpole", "tadpole"),
        ("axolotl", "axolotl"),
        ("sulfur_cube", "sulfur_cube"),
    ] {
        with_world(GameMode::Survival, move |h| {
            let full = format!("minecraft:{bucket}_bucket");
            loaded(h, "minecraft:dispenser", &[(&full, 1)]);
            fire(h);
            assert_eq!(count(h, AT, &full), 0, "{bucket}");
            assert_eq!(count(h, AT, "minecraft:bucket"), 1, "{bucket}");
            let mobs = spawned(h);
            let let_out = mobs
                .iter()
                .filter(|(kind, _)| *kind == format!("minecraft:{mob}"));
            assert_eq!(let_out.count(), 1, "{bucket}: {mobs:?}");
            let water = h.block_name(FRONT) == "minecraft:water";
            assert_eq!(water, bucket != "sulfur_cube", "{bucket}");
        });
    }
}

/// Glowstone charges an anchor up to its fourth charge and is kept then; a carved
/// pumpkin finishes a golem, and pops out where there is none to finish.
#[test]
fn glowstone_charges_an_anchor_and_a_pumpkin_builds_a_golem() {
    with_world(GameMode::Survival, |h| {
        let anchor = |h: &mut Harness, charge| {
            h.state(
                "minecraft:respawn_anchor",
                &[("respawn_anchor_charge", StateValue::Int(charge))],
            )
        };
        let (three, full) = (anchor(h, 3), anchor(h, 4));
        set_block(h.world(), FRONT, three, false);
        loaded(h, "minecraft:dispenser", &[("minecraft:glowstone", 3)]);
        fire(h);
        assert_eq!(block_at(h.world(), FRONT.into()), Some(full));
        assert_eq!(count(h, AT, "minecraft:glowstone"), 2);
        fire(h);
        assert_eq!(count(h, AT, "minecraft:glowstone"), 2);
        assert_eq!(lying(h.world(), "minecraft:glowstone"), 0);

        let air = h.state("minecraft:air", &[]);
        set_block(h.world(), FRONT, air, false);
        loaded(h, "minecraft:dispenser", &[("minecraft:carved_pumpkin", 2)]);
        fire(h);
        assert_eq!(count(h, AT, "minecraft:carved_pumpkin"), 1);
        assert_eq!(lying(h.world(), "minecraft:carved_pumpkin"), 1);

        let snow = h.state("minecraft:snow", &[]);
        for down in 1..=2 {
            set_block(h.world(), FRONT - IVec3::Y * down, snow, false);
        }
        fire(h);
        assert_eq!(count(h, AT, "minecraft:carved_pumpkin"), 0);
        assert_eq!(lying(h.world(), "minecraft:carved_pumpkin"), 1);
        assert_eq!(h.block_name(FRONT), "minecraft:air");
        assert!(
            spawned(h)
                .iter()
                .any(|(actor, _)| actor == "minecraft:snow_golem")
        );
    });
}

/// A dispenser triggered as the server stops has it saved, and fires once after the
/// next start.
#[test]
fn a_shot_outlasts_a_restart() {
    use crate::world::ecs::ChunkData;
    with_world(GameMode::Survival, |h| {
        loaded(h, "minecraft:dropper", &[("minecraft:stone", 2)]);
        triggered(h.world(), AT);
        h.tick(1);
        let chunk = crate::server::game::block_actors::chunk_entity(h.world(), AT).unwrap();
        let data = h.world().entity_mut(chunk).take::<ChunkData>().unwrap();
        // Nothing of the last run is left but the chunk.
        h.world().insert_resource(BlockContainers::default());
        h.world().entity_mut(chunk).insert(data);
        h.tick(2);
        assert_eq!(count(h, AT, "minecraft:stone"), 1);
        h.world().insert_resource(BlockContainers::default());
        let data = h.world().entity_mut(chunk).take::<ChunkData>().unwrap();
        h.world().entity_mut(chunk).insert(data);
        h.tick(8);
        assert_eq!(count(h, AT, "minecraft:stone"), 1);
    });
}

/// A dispenser triggered as its chunk goes away fires once when that is back.
#[test]
fn a_shot_waits_for_its_chunk() {
    use crate::world::ecs::ChunkData;
    with_world(GameMode::Survival, |h| {
        loaded(h, "minecraft:dispenser", &[("minecraft:stone", 2)]);
        triggered(h.world(), AT);
        h.tick(1);
        let chunk = crate::server::game::block_actors::chunk_entity(h.world(), AT).unwrap();
        let data = h.world().entity_mut(chunk).take::<ChunkData>().unwrap();
        h.tick(8);
        h.world().entity_mut(chunk).insert(data);
        assert_eq!(count(h, AT, "minecraft:stone"), 2);
        h.tick(2);
        assert_eq!(count(h, AT, "minecraft:stone"), 1);
        h.tick(8);
        assert_eq!(count(h, AT, "minecraft:stone"), 1);
    });
}
