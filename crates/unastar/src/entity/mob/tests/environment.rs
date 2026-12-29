//! How the world acts on mobs, mob by mob through a ticking server: air
//! (`minecraft:breathable`), climbing (`minecraft:can_climb`,
//! `minecraft:block_climber`), the blocks that hold, freeze and prick them,
//! and how speed effects change the way the AI walks and flies.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::bedrock::codec::BedrockCodec;
use jolyne::valentine::types::DataItemEntryPayload;
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, arena, block, floor};
use crate::entity::components::{
    ActiveEffect, AirSupply, EffectType, Effects, GameMode, Health, OnGround, PhysicsBody,
    Position, RuntimeId, Velocity,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::effects;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::body::compile_breathable;
use crate::entity::mob::components::{KnockbackPower, RandomStrollGoal, TeleportConfig};
use crate::entity::mob::environment::exposure::Freezing;
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::state::{AttackTarget, Dead, LastHurt};
use crate::entity::mob::*;
use crate::item::test_support::stack;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::world::rules::Difficulty;

const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);

/// Every spawnable mob with `minecraft:breathable`, and whether its vanilla
/// definition lets it breathe water.
const BREATHERS: [(&str, bool); 76] = [
    ("minecraft:sulfur_cube", false),
    ("minecraft:allay", false),
    ("minecraft:ravager", false),
    ("minecraft:fox", false),
    ("minecraft:panda", false),
    ("minecraft:sniffer", false),
    ("minecraft:bogged", true),
    ("minecraft:cave_spider", false),
    ("minecraft:creeper", false),
    ("minecraft:drowned", true),
    ("minecraft:enderman", false),
    ("minecraft:endermite", false),
    ("minecraft:hoglin", false),
    ("minecraft:husk", true),
    ("minecraft:magma_cube", false),
    ("minecraft:parched", true),
    ("minecraft:parrot", false),
    ("minecraft:piglin", false),
    ("minecraft:phantom", true),
    ("minecraft:piglin_brute", false),
    ("minecraft:silverfish", false),
    ("minecraft:skeleton", true),
    ("minecraft:slime", false),
    ("minecraft:spider", false),
    ("minecraft:stray", true),
    ("minecraft:warden", false),
    ("minecraft:wither_skeleton", true),
    ("minecraft:zoglin", true),
    ("minecraft:zombie", true),
    ("minecraft:zombie_pigman", true),
    ("minecraft:zombie_villager_v2", true),
    ("minecraft:bat", false),
    ("minecraft:chicken", false),
    ("minecraft:cow", false),
    ("minecraft:mooshroom", false),
    ("minecraft:pig", false),
    ("minecraft:polar_bear", false),
    ("minecraft:sheep", false),
    ("minecraft:villager_v2", false),
    ("minecraft:wandering_trader", false),
    ("minecraft:cod", true),
    ("minecraft:salmon", true),
    ("minecraft:tropicalfish", true),
    ("minecraft:pufferfish", true),
    ("minecraft:squid", true),
    ("minecraft:glow_squid", true),
    ("minecraft:evocation_illager", false),
    ("minecraft:pillager", false),
    ("minecraft:vindicator", false),
    ("minecraft:witch", false),
    ("minecraft:armadillo", false),
    ("minecraft:cat", false),
    ("minecraft:goat", false),
    ("minecraft:ocelot", false),
    ("minecraft:rabbit", false),
    ("minecraft:wolf", false),
    ("minecraft:ghast", false),
    ("minecraft:snow_golem", false),
    ("minecraft:wither", true),
    ("minecraft:breeze", false),
    ("minecraft:axolotl", true),
    ("minecraft:turtle", true),
    ("minecraft:frog", true),
    ("minecraft:guardian", true),
    ("minecraft:elder_guardian", true),
    ("minecraft:nautilus", true),
    ("minecraft:zombie_nautilus", true),
    ("minecraft:camel", false),
    ("minecraft:camel_husk", true),
    ("minecraft:llama", false),
    ("minecraft:trader_llama", false),
    ("minecraft:horse", false),
    ("minecraft:donkey", false),
    ("minecraft:mule", false),
    ("minecraft:zombie_horse", true),
    ("minecraft:skeleton_horse", true),
];

/// Every spawnable mob with `minecraft:can_climb` that collides with blocks
/// (the vex flies through them).
const CLIMBERS: [&str; 53] = [
    "minecraft:copper_golem",
    "minecraft:sulfur_cube",
    "minecraft:fox",
    "minecraft:panda",
    "minecraft:sniffer",
    "minecraft:bogged",
    "minecraft:cave_spider",
    "minecraft:creeper",
    "minecraft:drowned",
    "minecraft:enderman",
    "minecraft:endermite",
    "minecraft:hoglin",
    "minecraft:husk",
    "minecraft:magma_cube",
    "minecraft:parched",
    "minecraft:silverfish",
    "minecraft:skeleton",
    "minecraft:slime",
    "minecraft:spider",
    "minecraft:stray",
    "minecraft:warden",
    "minecraft:wither_skeleton",
    "minecraft:zoglin",
    "minecraft:zombie",
    "minecraft:zombie_pigman",
    "minecraft:zombie_villager_v2",
    "minecraft:chicken",
    "minecraft:cow",
    "minecraft:mooshroom",
    "minecraft:pig",
    "minecraft:polar_bear",
    "minecraft:sheep",
    "minecraft:squid",
    "minecraft:glow_squid",
    "minecraft:evocation_illager",
    "minecraft:witch",
    "minecraft:armadillo",
    "minecraft:cat",
    "minecraft:goat",
    "minecraft:ocelot",
    "minecraft:rabbit",
    "minecraft:wolf",
    "minecraft:blaze",
    "minecraft:snow_golem",
    "minecraft:iron_golem",
    "minecraft:villager_v2",
    "minecraft:wandering_trader",
    "minecraft:wither",
    "minecraft:breeze",
    "minecraft:creaking",
    "minecraft:dolphin",
    "minecraft:camel",
    "minecraft:camel_husk",
];

/// An adult of `identifier` that neither thinks nor teleports.
fn still(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let mob = a.adult(identifier, feet);
    a.world()
        .entity_mut(mob)
        .remove::<(MobBrain, TeleportConfig)>();
    mob
}

/// Tick `ticks` times with `mob` put back at rest at `feet` before each.
fn hold(a: &mut Arena, mob: Entity, feet: DVec3, ticks: u64) {
    for _ in 0..ticks {
        let world = a.world();
        world.get_mut::<Position>(mob).unwrap().0 = feet;
        world.get_mut::<Velocity>(mob).unwrap().0 = DVec3::ZERO;
        a.ticks(1);
    }
}

fn flag(world: &World, mob: Entity, index: u32) -> bool {
    world.get::<ActorFlags>(mob).unwrap().get(index).unwrap()
}

fn air(world: &World, mob: Entity) -> i32 {
    world.get::<AirSupply>(mob).unwrap().current_ticks
}

fn health(world: &World, mob: Entity) -> f32 {
    world.get::<Health>(mob).unwrap().current
}

fn give(a: &mut Arena, mob: Entity, effect: EffectType, level: u8) {
    effects::give(a.world(), mob, effect, ActiveEffect::new(level, 100_000));
}

/// The arena's floor under water up to y = 72.
fn pool(seed: u64) -> Arena {
    let water = block("minecraft:water");
    arena(seed, Difficulty::Normal, GameMode::Creative, move |pos| {
        (64..=72).contains(&pos.y).then_some(water)
    })
}

/// The column of `name` at the mob's place, up over the ghast's eyes.
fn bury(a: &mut Arena, name: &str) {
    for y in 64..=67 {
        a.set_block(IVec3::new(0, y, 0), name);
    }
}

/// The `SetActorData` rows `key` of `mob` among `packets`.
fn data_rows(packets: &[McpePacketData], mob: i64, key: u32) -> Vec<DataItemEntryPayload> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::SetActorDataPacket(data)
                if data.target_runtime_id.actor_runtime_id == mob as u64 =>
            {
                Some(&data.actor_data.data)
            }
            _ => None,
        })
        .flatten()
        .filter(|row| row.id == key)
        .map(|row| row.payload.clone())
        .collect()
}

/// `minecraft:breathable` under water: a mob that breathes it keeps its air
/// and its `BREATHING` flag; every other one loses both the flag and an air
/// tick a tick, and is hurt by drowning when the last one goes.
#[test]
fn every_mob_breathes_or_drowns_under_water_by_its_definition() {
    for (identifier, breathes_water) in BREATHERS {
        let mut a = pool(300);
        let mob = still(&mut a, identifier, GROUND);
        let full = air(a.world(), mob);
        assert_eq!(full, 300, "{identifier}");
        // Its `AddActor` tick: not a breath yet.
        hold(&mut a, mob, GROUND, 1);
        assert_eq!(air(a.world(), mob), full, "{identifier}");
        assert!(
            !flag(a.world(), mob, actor_flags::BREATHING),
            "{identifier}"
        );
        hold(&mut a, mob, GROUND, 5);
        let lost = if breathes_water { 0 } else { 5 };
        assert_eq!(air(a.world(), mob), full - lost, "{identifier}");
        assert_eq!(
            flag(a.world(), mob, actor_flags::BREATHING),
            breathes_water,
            "{identifier}"
        );

        a.world().get_mut::<AirSupply>(mob).unwrap().current_ticks = 2;
        let before = health(a.world(), mob);
        hold(&mut a, mob, GROUND, 1);
        let world = a.world();
        if breathes_water {
            assert_eq!(air(world, mob), full, "{identifier} breathes again");
            // A new wither still grows, by 3 a tick on normal (`super::wither`).
            let grown = if identifier == "minecraft:wither" {
                3.0
            } else {
                0.0
            };
            assert_eq!(health(world, mob), before + grown, "{identifier}");
            continue;
        }
        assert_eq!(air(world, mob), 1, "{identifier}");
        hold(&mut a, mob, GROUND, 1);
        let world = a.world();
        assert_eq!(air(world, mob), 0, "{identifier}");
        assert_eq!(
            world.get::<LastHurt>(mob).map(|hurt| hurt.cause),
            Some(ActorDamageCause::Drowning),
            "{identifier}"
        );
        // Water itself hurts these two, under the same hurt timer.
        if !["minecraft:enderman", "minecraft:snow_golem"].contains(&identifier) {
            let taken = before - health(world, mob);
            assert_eq!(taken, 2.0f32.min(before), "{identifier}");
        }
    }
}

/// Set the block at `pos` with `kept` in its second layer: the water a
/// waterlogged block keeps.
pub(super) fn set_layers(a: &mut Arena, pos: IVec3, state: u32, kept: u32) {
    use crate::world::ecs::{
        ChunkData, ChunkManager, world_to_chunk_coords, world_to_local_coords,
    };
    let world = a.world();
    let (cx, cz) = world_to_chunk_coords(pos.x, pos.z);
    let chunk = world
        .resource::<ChunkManager>()
        .get_by_coords(cx, cz)
        .unwrap();
    let (x, y, z) = world_to_local_coords(pos.x, pos.y, pos.z);
    world
        .get_mut::<ChunkData>(chunk)
        .unwrap()
        .inner
        .set_block_layers(x, y, z, state, Some(kept));
}

/// Water that a block keeps is water to a mob's breath, in the second layer
/// or, for the kelp and seagrass older Bedrock-style worlds have without it,
/// the plant itself: a cow holds its breath there and a mob with the
/// cod's `minecraft:breathable` breathes. In the same slab without water it
/// is the other way round. (The cod itself: `aquatic_facets`.)
#[test]
fn mobs_breathe_and_drown_in_kelp_and_waterlogged_blocks() {
    let cod = unastar_data::actor_definitions::get("minecraft:cod").unwrap();
    let cod = serde_json::from_value(cod.components["minecraft:breathable"].clone()).unwrap();
    let cod = compile_breathable(&cod).unwrap();
    assert!(cod.breathes_water && !cod.breathes_air);
    let (kelp, seagrass) = (block("minecraft:kelp"), block("minecraft:seagrass"));
    let (air_state, water) = (block("minecraft:air"), block("minecraft:water"));
    // A cow's head is in the open lower half of a top slab.
    let slab = BlockRegistry::vanilla()
        .get_by_name("minecraft:oak_slab")
        .unwrap();
    let slab = slab
        .with_state_value(
            slab.default_state_id,
            "minecraft:vertical_half",
            StateValue::Str("top"),
        )
        .unwrap();
    for (name, state, kept, wet) in [
        ("generated kelp", kelp, air_state, true),
        ("kelp", kelp, water, true),
        ("generated seagrass", seagrass, air_state, true),
        ("seagrass", seagrass, water, true),
        ("a waterlogged slab", slab, water, true),
        ("a dry slab", slab, air_state, false),
    ] {
        for fish in [false, true] {
            let mut a = floor(317, Difficulty::Normal, GameMode::Creative);
            let mob = still(&mut a, "minecraft:cow", GROUND);
            if fish {
                a.world().entity_mut(mob).insert(cod.clone());
            }
            set_layers(&mut a, IVec3::new(0, 65, 0), state, kept);
            hold(&mut a, mob, GROUND, 1);
            hold(&mut a, mob, GROUND, 6);
            let breathes = fish == wet;
            let world = a.world();
            assert_eq!(
                air(world, mob),
                if breathes { 300 } else { 294 },
                "{name}, a cod's breath: {fish}"
            );
            assert_eq!(
                flag(world, mob, actor_flags::BREATHING),
                breathes,
                "{name}, a cod's breath: {fish}"
            );
        }
    }
}

/// A cow sunk in a kelp forest, or in corals that keep their water in the
/// second layer, swims up as in open water, and does not drown.
#[test]
fn a_cow_swims_up_through_kelp_and_waterlogged_plants() {
    let stone = block("minecraft:stone");
    for (name, kept) in [
        ("minecraft:kelp", "minecraft:air"),
        ("minecraft:tube_coral", "minecraft:water"),
    ] {
        let (plant, kept) = (block(name), block(kept));
        // A pit 7 blocks wide from y 53 to 63, full of the plant.
        let mut a = arena(
            318,
            Difficulty::Normal,
            GameMode::Creative,
            move |pos| match pos.y {
                52 => Some(stone),
                53..=63 if pos.x.abs() > 3 || pos.z.abs() > 3 => Some(stone),
                53..=63 => Some(plant),
                _ => None,
            },
        );
        for x in -3..=3 {
            for y in 53..=63 {
                for z in -3..=3 {
                    set_layers(&mut a, IVec3::new(x, y, z), plant, kept);
                }
            }
        }
        let cow = a.adult("minecraft:cow", DVec3::new(0.5, 56.0, 0.5));
        a.world().entity_mut(cow).remove::<RandomStrollGoal>();
        let full = health(a.world(), cow);
        a.ticks(120);
        let feet = a.feet(cow);
        assert!(feet.y > 61.5, "{name}: still sunk at {feet}");
        a.ticks(280);
        assert_eq!(health(a.world(), cow), full, "{name}: it drowned");
    }
}

/// Vanilla mobs author `suffocate_time` 0: out of air they are hurt as often
/// as the hurt timer lets, until they die; air above the water saves them at
/// once.
#[test]
fn a_cow_out_of_air_drowns_and_one_that_surfaces_recovers() {
    for surfaces in [false, true] {
        let mut a = pool(301);
        let cow = still(&mut a, "minecraft:cow", GROUND);
        hold(&mut a, cow, GROUND, 2);
        a.world().get_mut::<AirSupply>(cow).unwrap().current_ticks = 1;
        let mut left = health(a.world(), cow);
        let mut hits = Vec::new();
        for tick in 0..100u32 {
            if a.world().get::<Dead>(cow).is_some() {
                break;
            }
            if surfaces && hits.len() == 2 {
                hold(&mut a, cow, GROUND + DVec3::Y * 9.0, 1);
                assert_eq!(air(a.world(), cow), 300, "a full breath");
                assert!(flag(a.world(), cow, actor_flags::BREATHING));
                break;
            }
            hold(&mut a, cow, GROUND, 1);
            let now = health(a.world(), cow);
            if now < left {
                hits.push(tick);
                left = now;
            }
        }
        assert!(
            hits.windows(2).all(|pair| pair[1] - pair[0] == 10),
            "hits at {hits:?}"
        );
        assert_eq!(a.world().get::<Dead>(cow).is_some(), !surfaces);
    }
}

/// Water Breathing lets a mob breathe under water, and its air refills.
#[test]
fn water_breathing_keeps_a_mob_from_drowning() {
    let mut a = pool(302);
    let pig = still(&mut a, "minecraft:pig", GROUND);
    hold(&mut a, pig, GROUND, 10);
    assert!(air(a.world(), pig) < 300);
    give(&mut a, pig, EffectType::WATER_BREATHING, 0);
    hold(&mut a, pig, GROUND, 1);
    assert_eq!(air(a.world(), pig), 300);
    assert!(flag(a.world(), pig, actor_flags::BREATHING));
}

/// Inside a solid block every mob suffocates from its seventh tick there on, one that
/// breathes water too (`super::nether_bds` has 24 kinds on BDS). Glass suffocates
/// nobody, and neither does stone under Water Breathing.
#[test]
fn mobs_suffocate_inside_solid_blocks() {
    for (identifier, _) in BREATHERS {
        if identifier == "minecraft:wither" {
            continue; // Nothing hurts one that still grows, and no grown one was tried.
        }
        let mut a = floor(303, Difficulty::Normal, GameMode::Creative);
        bury(&mut a, "minecraft:stone");
        let mob = still(&mut a, identifier, GROUND);
        hold(&mut a, mob, GROUND, 1);
        let before = health(a.world(), mob);
        hold(&mut a, mob, GROUND, 6);
        assert_eq!(health(a.world(), mob), before, "{identifier}: too early");
        hold(&mut a, mob, GROUND, 2);
        let world = a.world();
        assert_eq!(before - health(world, mob), 2.0, "{identifier}");
        assert_eq!(
            world.get::<LastHurt>(mob).map(|hurt| hurt.cause),
            Some(ActorDamageCause::Suffocation),
            "{identifier}"
        );
        assert!(!flag(world, mob, actor_flags::BREATHING), "{identifier}");
    }
    for (name, effect) in [
        ("minecraft:glass", None),
        ("minecraft:stone", Some(EffectType::WATER_BREATHING)),
    ] {
        let mut a = floor(304, Difficulty::Normal, GameMode::Creative);
        bury(&mut a, name);
        let cow = still(&mut a, "minecraft:cow", GROUND);
        if let Some(effect) = effect {
            give(&mut a, cow, effect, 0);
        }
        let before = health(a.world(), cow);
        hold(&mut a, cow, GROUND, 30);
        assert_eq!(health(a.world(), cow), before, "{name}");
        assert_eq!(air(a.world(), cow), 300, "{name}");
    }
}

/// The first update a viewer gets of a new mob turns `BREATHING` on: the
/// cow's whole flag word is the one BDS sent for each of its cows.
#[test]
fn a_new_mob_starts_breathing_with_the_flags_bds_sent() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../effects/testdata/bds-1.26.51-effects.json"
    ))
    .unwrap();
    let mut bds = Vec::new();
    for (key, item) in fixture["items"].as_object().unwrap() {
        if !key.starts_with("cow|") {
            continue;
        }
        bds.extend(
            item["packets"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|packet| packet["about"] == "mob" && packet["kind"] == "data")
                .find_map(|packet| packet["data"]["0"].as_i64()),
        );
    }
    assert!(bds.len() > 10 && bds.iter().all(|word| *word == bds[0]));

    let mut a = floor(305, Difficulty::Easy, GameMode::Creative);
    let cow = still(&mut a, "minecraft:cow", GROUND);
    let id = a.world().get::<RuntimeId>(cow).unwrap().0;
    a.ticks(5);
    let packets = a.packets();
    let words: Vec<i64> = data_rows(&packets, id, ids::RESERVED_0)
        .into_iter()
        .map(|payload| match payload {
            DataItemEntryPayload::DataItemInt64Payload(word) => word.value,
            other => panic!("flags {other:?}"),
        })
        .collect();
    assert_eq!(words, [bds[0]]);
}

/// A diving mob's air reaches its viewers tick by tick.
#[test]
fn viewers_are_sent_the_air_a_mob_loses() {
    let mut a = pool(306);
    let cow = still(&mut a, "minecraft:cow", GROUND);
    let id = a.world().get::<RuntimeId>(cow).unwrap().0;
    hold(&mut a, cow, GROUND, 5);
    let packets = a.packets();
    let sent: Vec<i16> = data_rows(&packets, id, ids::AIR_SUPPLY)
        .into_iter()
        .map(|payload| match payload {
            DataItemEntryPayload::DataItemShortPayload(air) => air.value,
            other => panic!("air {other:?}"),
        })
        .collect();
    assert_eq!(sent, [299, 298, 297, 296]);
}

/// `minecraft:can_climb`: walking against a wall behind vines, every mob
/// climbs them at 0.2 a tick, and holds a fall in them to that.
#[test]
fn every_climbing_mob_climbs_vines_it_walks_into() {
    let (stone, vine, grass) = (
        block("minecraft:stone"),
        block("minecraft:vine"),
        block("minecraft:grass_block"),
    );
    for identifier in CLIMBERS {
        let mut a = arena(
            307,
            Difficulty::Normal,
            GameMode::Creative,
            move |pos| match (pos.y, pos.z) {
                (63, _) => Some(grass),
                (64..=74, 1) => Some(stone),
                (64..=74, -2..=0) => Some(vine),
                _ => None,
            },
        );
        let mob = still(&mut a, identifier, DVec3::new(0.5, SURFACE, -0.5));
        assert!(flag(a.world(), mob, actor_flags::CANCLIMB), "{identifier}");
        let half = a.world().get::<PhysicsBody>(mob).unwrap().width / 2.0;
        let feet = DVec3::new(0.5, SURFACE, 1.0 - half);
        a.world().get_mut::<Position>(mob).unwrap().0 = feet;
        for _ in 0..20 {
            a.world().get_mut::<Velocity>(mob).unwrap().0.z = 0.1;
            a.ticks(1);
        }
        let top = a.feet(mob).y;
        // The first move only finds the wall.
        assert!(
            (3.5..=3.9).contains(&(top - SURFACE)),
            "{identifier} climbed to {top}"
        );
        // Let go, it comes to slide down at 0.2.
        let mut last = top;
        let mut slowest = 0.0f64;
        for _ in 0..10 {
            a.world().get_mut::<Velocity>(mob).unwrap().0.z = 0.0;
            a.ticks(1);
            let now = a.feet(mob).y;
            slowest = slowest.max(last - now);
            last = now;
        }
        assert!(
            slowest > 0.0 && slowest <= 0.2 + 1.0e-9,
            "{identifier} fell {slowest} a tick"
        );
    }
}

/// A player on top of a scaffolding tower is followed up it: by a jump from
/// top to top, or with `minecraft:block_climber` by climbing.
#[test]
fn mobs_follow_a_player_up_scaffolding() {
    for identifier in [
        "minecraft:endermite",
        "minecraft:silverfish",
        "minecraft:fox",
        "minecraft:rabbit",
        "minecraft:zombie",
    ] {
        let mut a = floor(308, Difficulty::Normal, GameMode::Survival);
        for x in 11..=13 {
            for y in 64..=66 {
                for z in 11..=13 {
                    a.set_block(IVec3::new(x, y, z), "minecraft:scaffolding");
                }
            }
        }
        a.move_player(DVec3::new(12.5, 67.0, 12.5));
        let player = a.player;
        let mob = a.adult(identifier, DVec3::new(8.5, SURFACE, 12.5));
        if ["minecraft:fox", "minecraft:rabbit"].contains(&identifier) {
            // Neither would come by itself.
            super::row_facets::borrow_hunt(&mut a, mob, "minecraft:zombie");
        }
        let climbs = identifier != "minecraft:zombie";
        assert_eq!(
            a.world()
                .get::<PhysicsBody>(mob)
                .unwrap()
                .blocks
                .climbs_scaffolding,
            climbs,
            "{identifier}"
        );
        let mut top = 0.0f64;
        for _ in 0..800 {
            // The player lives through the hits.
            *a.world().get_mut::<Health>(player).unwrap() = Health::new(1_000.0);
            a.ticks(1);
            top = top.max(a.feet(mob).y);
            if top >= 67.0 {
                break;
            }
        }
        assert!(top >= 67.0, "{identifier} got up to {top}");
    }
}

/// Cobwebs hold every falling mob but the spiders, whose
/// `minecraft:block_movement_slowdown_immunity` names them; a sweet berry
/// bush holds the spiders too.
#[test]
fn cobwebs_hold_mobs_but_not_spiders() {
    for (identifier, immune) in [
        ("minecraft:cow", false),
        ("minecraft:zombie", false),
        ("minecraft:spider", true),
        ("minecraft:cave_spider", true),
    ] {
        for (name, falls) in [
            ("minecraft:web", immune),
            ("minecraft:sweet_berry_bush", false),
        ] {
            let (held, grass) = (block(name), block("minecraft:grass_block"));
            let mut a = arena(
                309,
                Difficulty::Normal,
                GameMode::Creative,
                move |pos| match pos.y {
                    63 => Some(grass),
                    64..=73 => Some(held),
                    _ => None,
                },
            );
            let mob = still(&mut a, identifier, DVec3::new(0.5, 73.0, 0.5));
            a.ticks(20);
            let feet = a.feet(mob).y;
            assert_eq!(feet < 65.0, falls, "{identifier} in {name}: at {feet}");
        }
    }
}

/// `minecraft:can_stand_on_powder_snow` and leather boots carry a mob on
/// powder snow; any other sinks to the ground under it.
#[test]
fn only_light_and_booted_mobs_stand_on_powder_snow() {
    for (identifier, boots, stands) in [
        ("minecraft:endermite", None, true),
        ("minecraft:silverfish", None, true),
        ("minecraft:rabbit", None, true),
        ("minecraft:fox", None, true),
        ("minecraft:cow", None, false),
        ("minecraft:zombie", Some("minecraft:iron_boots"), false),
        ("minecraft:zombie", Some("minecraft:leather_boots"), true),
    ] {
        let mut a = floor(310, Difficulty::Normal, GameMode::Creative);
        for x in -2..=2 {
            for z in -2..=2 {
                for y in 64..=65 {
                    a.set_block(IVec3::new(x, y, z), "minecraft:powder_snow");
                }
            }
        }
        let mob = still(&mut a, identifier, DVec3::new(0.5, 66.5, 0.5));
        if let Some(boots) = boots {
            let mut gear = MobEquipment::default();
            gear.set(GearSlot::Feet, stack(boots, 1), false);
            a.world().entity_mut(mob).insert(gear);
        }
        a.ticks(60);
        assert!(a.world().get::<OnGround>(mob).unwrap().0, "{identifier}");
        let height = if stands { 66.0 } else { 64.0 };
        let feet = a.feet(mob).y;
        assert!(
            (feet - height).abs() < 1.0e-9,
            "{identifier} with {boots:?}: at {feet}"
        );
    }
}

/// The freezing BDS sent for a player sinking into powder snow
/// (`player_life/testdata/bds-1.26.51-movement.json`, `powder_snow_10`):
/// each strength, and each amount of the movement modifier.
fn bds_freezing() -> (Vec<f32>, Vec<f32>) {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../player_life/testdata/bds-1.26.51-movement.json"
    ))
    .unwrap();
    let (mut strengths, mut amounts) = (Vec::new(), Vec::new());
    for hex in fixture["phases"]["powder_snow_10"]["packets"]
        .as_array()
        .unwrap()
    {
        let hex = hex.as_str().unwrap();
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        // One byte of packet id.
        let mut payload = &bytes[1..];
        match bytes[0] {
            0x27 => {
                let packet =
                    jolyne::valentine::SetActorDataPacket::decode(&mut payload, ()).unwrap();
                strengths.extend(packet.actor_data.data.iter().filter_map(freezing_strength));
            }
            0x1d => {
                let packet =
                    jolyne::valentine::UpdateAttributesPacket::decode(&mut payload, ()).unwrap();
                let ours = Freezing(1.0).slowdown().to_wire();
                let Some(modifier) = packet
                    .attribute_list
                    .iter()
                    .filter(|row| row.name == "minecraft:movement")
                    .flat_map(|row| &row.modifiers)
                    .rfind(|modifier| modifier.name == ours.name)
                else {
                    continue;
                };
                assert_eq!(modifier.id, ours.id);
                assert_eq!(modifier.operation, ours.operation);
                assert_eq!(modifier.operand, ours.operand);
                assert_eq!(modifier.is_serializable, ours.is_serializable);
                amounts.push(modifier.amount);
            }
            _ => {}
        }
    }
    (strengths, amounts)
}

fn freezing_strength(row: &jolyne::valentine::types::DataItemEntry) -> Option<f32> {
    match &row.payload {
        DataItemEntryPayload::DataItemFloatPayload(strength)
            if row.id == ids::FREEZING_EFFECT_STRENGTH =>
        {
            Some(strength.value)
        }
        _ => None,
    }
}

/// A cow in powder snow freezes, and slows, tick by tick exactly as BDS
/// froze and slowed a player.
#[test]
fn a_mob_freezes_and_slows_in_powder_snow_as_bds_froze_a_player() {
    let (strengths, amounts) = bds_freezing();
    assert!(strengths.len() > 30 && strengths.len() == amounts.len());

    let mut a = floor(311, Difficulty::Normal, GameMode::Creative);
    bury(&mut a, "minecraft:powder_snow");
    let cow = still(&mut a, "minecraft:cow", GROUND);
    let id = a.world().get::<RuntimeId>(cow).unwrap().0;
    hold(&mut a, cow, GROUND, 1);
    a.packets();
    hold(&mut a, cow, GROUND, strengths.len() as u64 - 1);
    let packets = a.packets();
    let ours: Vec<f32> = data_rows(&packets, id, ids::FREEZING_EFFECT_STRENGTH)
        .into_iter()
        .map(|payload| match payload {
            DataItemEntryPayload::DataItemFloatPayload(strength) => strength.value,
            other => panic!("strength {other:?}"),
        })
        .collect();
    // The first strength came with the `AddActor`.
    assert_eq!(ours, strengths[1..]);
    let mut slowed = Vec::new();
    for packet in &packets {
        if let McpePacketData::UpdateAttributesPacket(update) = packet
            && update.target_runtime_id.actor_runtime_id == id as u64
            && let Some(row) = update
                .attribute_list
                .iter()
                .rfind(|row| row.name == "minecraft:movement" && !row.modifiers.is_empty())
        {
            let amount = row.modifiers[0].amount;
            assert_eq!(row.current_value, 0.25 + amount);
            slowed.push(amount);
        }
    }
    assert_eq!(slowed, amounts[1..]);
}

/// Frozen through, a mob is hurt every 40 ticks, five times as much with
/// `minecraft:freezing_vulnerable`; `minecraft:freezing_immune` and leather
/// armour keep it from freezing. Out of the snow it thaws.
#[test]
fn frozen_mobs_are_hurt_unless_immune_or_in_leather() {
    for (identifier, chest, damage) in [
        ("minecraft:pig", None, Some(1.0)),
        ("minecraft:magma_cube", None, Some(5.0)),
        ("minecraft:strider", None, Some(5.0)),
        ("minecraft:blaze", None, Some(5.0)),
        ("minecraft:snow_golem", None, None),
        ("minecraft:skeleton", None, None),
        ("minecraft:stray", None, None),
        ("minecraft:polar_bear", None, None),
        ("minecraft:creaking", None, None),
        // All the undead are since 1.26.70.
        ("minecraft:zombie", None, None),
        ("minecraft:husk", None, None),
        ("minecraft:drowned", None, None),
        ("minecraft:zombie_villager_v2", None, None),
        ("minecraft:zombie_pigman", None, None),
        ("minecraft:bogged", None, None),
        ("minecraft:parched", None, None),
        ("minecraft:wither_skeleton", None, None),
        ("minecraft:zoglin", None, None),
        ("minecraft:skeleton_horse", None, None),
        ("minecraft:zombie_horse", None, None),
        ("minecraft:camel_husk", None, None),
        (
            "minecraft:pillager",
            Some("minecraft:iron_chestplate"),
            Some(1.0),
        ),
        (
            "minecraft:pillager",
            Some("minecraft:leather_chestplate"),
            None,
        ),
    ] {
        let mut a = floor(312, Difficulty::Normal, GameMode::Creative);
        bury(&mut a, "minecraft:powder_snow");
        let mob = still(&mut a, identifier, GROUND);
        let mut gear = MobEquipment::default();
        if let Some(chest) = chest {
            gear.set(GearSlot::Chest, stack(chest, 1), false);
        }
        a.world().entity_mut(mob).insert(gear);
        *a.world().get_mut::<Health>(mob).unwrap() = Health::new(100.0);
        hold(&mut a, mob, GROUND, 140);
        assert_eq!(health(a.world(), mob), 100.0, "{identifier}: not yet");
        assert_eq!(
            a.world().get::<Freezing>(mob).is_some(),
            damage.is_some(),
            "{identifier} {chest:?}"
        );
        // Two hits fall in any 80 ticks.
        hold(&mut a, mob, GROUND, 80);
        let world = a.world();
        assert_eq!(
            100.0 - health(world, mob),
            damage.unwrap_or(0.0) * 2.0,
            "{identifier} {chest:?}"
        );
        if damage.is_some() {
            assert_eq!(
                world.get::<LastHurt>(mob).map(|hurt| hurt.cause),
                Some(ActorDamageCause::Freezing)
            );
        }
        bury(&mut a, "minecraft:air");
        let mut thawing = 0;
        while a.world().get::<Freezing>(mob).is_some() {
            hold(&mut a, mob, GROUND, 1);
            thawing += 1;
            assert!(thawing <= 72, "{identifier} stays frozen");
        }
    }
}

/// Moving inside a grown sweet berry bush hurts by contact; standing still
/// in it does not.
#[test]
fn a_mob_moving_in_a_sweet_berry_bush_is_pricked() {
    let entry = BlockRegistry::vanilla()
        .get_by_name("minecraft:sweet_berry_bush")
        .unwrap();
    let grown = entry
        .with_state_value(entry.default_state_id, "growth", StateValue::Int(3))
        .unwrap();
    let grass = block("minecraft:grass_block");
    let mut a = arena(
        313,
        Difficulty::Normal,
        GameMode::Creative,
        move |pos| match pos.y {
            63 => Some(grass),
            64 => Some(grown),
            _ => None,
        },
    );
    let cow = still(&mut a, "minecraft:cow", GROUND);
    let before = health(a.world(), cow);
    hold(&mut a, cow, GROUND, 20);
    assert_eq!(health(a.world(), cow), before, "standing still");
    a.world().get_mut::<Velocity>(cow).unwrap().0.x = 0.1;
    a.ticks(1);
    let world = a.world();
    assert_eq!(health(world, cow), before - 1.0);
    assert_eq!(
        world.get::<LastHurt>(cow).map(|hurt| hurt.cause),
        Some(ActorDamageCause::Contact)
    );
}

/// Cacti, burning campfires, wither roses and magma act on a mob as on a
/// player; magma spares what is immune to fire, campfires do not.
#[test]
fn blocks_that_hurt_players_hurt_mobs() {
    use ActorDamageCause as Cause;
    let feet = IVec3::new(0, 64, 0);
    for (name, at, identifier, cause) in [
        (
            "minecraft:cactus",
            feet,
            "minecraft:cow",
            Some(Cause::Contact),
        ),
        (
            "minecraft:campfire",
            feet,
            "minecraft:cow",
            Some(Cause::Campfire),
        ),
        (
            "minecraft:soul_campfire",
            feet,
            "minecraft:cow",
            Some(Cause::SoulCampfire),
        ),
        (
            "minecraft:campfire",
            feet,
            "minecraft:blaze",
            Some(Cause::Campfire),
        ),
        (
            "minecraft:magma",
            feet - IVec3::Y,
            "minecraft:cow",
            Some(Cause::Magma),
        ),
        ("minecraft:magma", feet - IVec3::Y, "minecraft:blaze", None),
        ("minecraft:stone", feet - IVec3::Y, "minecraft:cow", None),
    ] {
        let mut a = floor(315, Difficulty::Normal, GameMode::Creative);
        a.set_block(at, name);
        // Beside the middle, where the cactus leaves a sixteenth of its cell.
        let beside = match name {
            "minecraft:cactus" => DVec3::new(-0.41, 64.0, 0.5),
            _ => GROUND,
        };
        let mob = still(&mut a, identifier, beside);
        if at == feet {
            hold(&mut a, mob, beside, 45);
        } else {
            // A body held at rest never falls onto the block under it.
            a.ticks(45);
        }
        let hurt = a.world().get::<LastHurt>(mob).map(|hurt| hurt.cause);
        assert_eq!(hurt, cause, "{identifier} and {name}");
    }
}

#[test]
fn a_wither_rose_withers_mobs_but_not_on_peaceful() {
    for (difficulty, withers) in [(Difficulty::Easy, true), (Difficulty::Peaceful, false)] {
        let mut a = floor(317, difficulty, GameMode::Creative);
        a.set_block(IVec3::new(0, 64, 0), "minecraft:wither_rose");
        let cow = still(&mut a, "minecraft:cow", GROUND);
        hold(&mut a, cow, GROUND, 3);
        let effects = a.world().get::<Effects>(cow);
        let withered = effects.is_some_and(|effects| effects.has(EffectType::WITHER));
        assert_eq!(withered, withers, "{difficulty:?}");
    }
}

/// Lava in a cauldron hurts a mob in it as lava does, unless it is immune to fire.
#[test]
fn lava_in_a_cauldron_hurts_mobs() {
    let cauldron = BlockRegistry::vanilla()
        .get_by_name("minecraft:cauldron")
        .unwrap();
    let holding = |liquid| {
        let state = cauldron
            .with_state_value(
                cauldron.default_state_id,
                "cauldron_liquid",
                StateValue::Str(liquid),
            )
            .unwrap();
        cauldron
            .with_state_value(state, "fill_level", StateValue::Int(6))
            .unwrap()
    };
    for (liquid, identifier, cause) in [
        ("lava", "minecraft:cow", Some(ActorDamageCause::Lava)),
        ("lava", "minecraft:blaze", None),
        ("water", "minecraft:cow", None),
    ] {
        let mut a = floor(319, Difficulty::Normal, GameMode::Creative);
        let state = holding(liquid);
        crate::server::game::blocks::set_block(a.world(), IVec3::new(0, 64, 0), state, false);
        let inside = GROUND + DVec3::Y * 0.3125;
        let mob = still(&mut a, identifier, inside);
        hold(&mut a, mob, inside, 15);
        let hurt = a.world().get::<LastHurt>(mob).map(|hurt| hurt.cause);
        assert_eq!(hurt, cause, "{identifier} in {liquid}");
    }
}

/// A campfire that was put out hurts nobody.
#[test]
fn a_campfire_that_does_not_burn_spares_mobs() {
    let campfire = BlockRegistry::vanilla()
        .get_by_name("minecraft:campfire")
        .unwrap();
    let out = campfire
        .with_state_value(
            campfire.default_state_id,
            "extinguished",
            StateValue::Byte(1),
        )
        .unwrap();
    let grass = block("minecraft:grass_block");
    let mut a = arena(
        316,
        Difficulty::Normal,
        GameMode::Creative,
        move |pos| match pos.y {
            63 => Some(grass),
            64 => Some(out),
            _ => None,
        },
    );
    let cow = still(&mut a, "minecraft:cow", GROUND);
    let before = health(a.world(), cow);
    hold(&mut a, cow, GROUND, 20);
    assert_eq!(health(a.world(), cow), before);
}

/// The ground steps a tempted `identifier` makes toward a player holding
/// `item`, 5 blocks east, from its first one.
fn tempted_steps(identifier: &str, item: &str, slowness: Option<u8>) -> Vec<f64> {
    let mut a = floor(314, Difficulty::Normal, GameMode::Survival);
    a.hold(item, 1);
    a.move_player(DVec3::new(8.5, SURFACE, 0.5));
    let mob = a.adult(identifier, DVec3::new(1.5, SURFACE, 0.5));
    if let Some(level) = slowness {
        give(&mut a, mob, EffectType::SLOWNESS, level);
    }
    let mut steps = Vec::new();
    let mut last = a.feet(mob);
    for _ in 0..200 {
        a.ticks(1);
        let feet = a.feet(mob);
        steps.push((feet - last).with_y(0.0).length());
        last = feet;
    }
    steps
}

/// Slowness slows the walk itself: a pig under Slowness I and a cow under
/// Slowness II tempted over level ground reach the speed BDS's reached
/// (`net/testdata/bds-1.26.51-replication.json`, `tempt-step-slowness*`).
#[test]
fn slowed_mobs_walk_as_fast_as_on_bds() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../net/testdata/bds-1.26.51-replication.json")).unwrap();
    for (trial, identifiers, item, level) in [
        (
            "pig|tempt-step-slowness1|natural",
            &["minecraft:pig"][..],
            "minecraft:carrot",
            0,
        ),
        // The mooshroom authors the cow's speed and tempt goal.
        (
            "cow|tempt-step-slowness2|natural",
            &["minecraft:cow", "minecraft:mooshroom"][..],
            "minecraft:wheat",
            1,
        ),
    ] {
        let samples = fixture["trials"][trial]["samples"].as_array().unwrap();
        let x = |sample: usize| samples[sample][0].as_f64().unwrap();
        // Level ground, before the step in its way.
        let bds = (1..30)
            .map(|sample| x(sample) - x(sample - 1))
            .fold(0.0, f64::max);
        for identifier in identifiers {
            let fastest = |slowness| {
                tempted_steps(identifier, item, slowness)
                    .into_iter()
                    .fold(0.0, f64::max)
            };
            let slowed = fastest(Some(level));
            assert!(
                (slowed - bds).abs() < 1.0e-4,
                "{identifier}: {slowed} a tick, BDS {bds}"
            );
            assert!(fastest(None) > bds * 1.2, "{identifier} unslowed");
        }
    }
}

/// The largest distance `mob` covers in a tick over `ticks` ticks.
fn fastest(a: &mut Arena, mob: Entity, ticks: u32) -> f64 {
    let player = a.player;
    let mut last = a.feet(mob);
    let mut fastest = 0.0f64;
    for _ in 0..ticks {
        *a.world().get_mut::<Health>(player).unwrap() = Health::new(1_000.0);
        a.ticks(1);
        let feet = a.feet(mob);
        if a.world().get::<OnGround>(mob).unwrap().0 {
            fastest = fastest.max((feet - last).with_y(0.0).length());
        }
        last = feet;
    }
    fastest
}

/// Speed and slowness change a zombie's chase: on the ground a walk's speed
/// goes with the square of the attribute.
#[test]
fn a_zombies_chase_follows_its_speed_effects() {
    let chase = |effect: Option<(EffectType, u8)>| {
        let mut a = floor(315, Difficulty::Normal, GameMode::Survival);
        let zombie = a.adult("minecraft:zombie", DVec3::new(0.5, SURFACE, 12.5));
        if let Some((effect, level)) = effect {
            give(&mut a, zombie, effect, level);
        }
        a.ticks(5);
        let speed = fastest(&mut a, zombie, 40);
        assert!(a.world().get::<AttackTarget>(zombie).is_some());
        speed
    };
    let plain = chase(None);
    assert!(plain > 0.05);
    for (effect, factor) in [(EffectType::SLOWNESS, 0.85f64), (EffectType::SPEED, 1.2)] {
        let ratio = chase(Some((effect, 0))) / plain;
        assert!(
            (ratio - factor * factor).abs() < 0.02,
            "{ratio} of the plain chase, expected {}",
            factor * factor
        );
    }
}

/// Slowness slows flying too: the vex's move control pushes by the slowed
/// attribute.
#[test]
fn slowness_slows_a_vexs_push() {
    // The usual change of its velocity a tick after its 0.91 drag: it pushes
    // the same distance every tick but the few it starts or ends a course in.
    let push = |slowed: bool| {
        let mut a = floor(316, Difficulty::Normal, GameMode::Creative);
        let vex = a.adult("minecraft:vex", DVec3::new(0.5, 72.0, 0.5));
        if slowed {
            give(&mut a, vex, EffectType::SLOWNESS, 1);
        }
        let mut steps = Vec::new();
        let mut last = a.feet(vex);
        for _ in 0..200 {
            a.ticks(1);
            let feet = a.feet(vex);
            steps.push(feet - last);
            last = feet;
        }
        let mut pushes: Vec<f64> = steps
            .windows(2)
            .map(|pair| (pair[1] - pair[0] * 0.91).length())
            .filter(|push| *push > 1.0e-6)
            .collect();
        assert!(pushes.len() > 40, "it hardly flew: {pushes:?}");
        pushes.sort_by(f64::total_cmp);
        pushes[pushes.len() / 2]
    };
    let ratio = push(true) / push(false);
    assert!((ratio - 0.7).abs() < 1.0e-3, "{ratio} of the plain push");
}

/// How a spider the player just hurt, two blocks away by day, leaves the air
/// it was knocked into: whether it leapt before it landed.
fn leaps_when_knocked_up(identifier: &str, seed: u64) -> bool {
    let mut a = floor(seed, Difficulty::Normal, GameMode::Survival);
    crate::world::clock::set_time(a.world(), 6_000);
    let spider = a.adult(identifier, DVec3::new(14.5, SURFACE, 12.5));
    a.ticks(20);
    a.world().get_mut::<Position>(spider).unwrap().0 = DVec3::new(14.5, SURFACE, 12.5);
    a.world().get_mut::<Velocity>(spider).unwrap().0 = DVec3::ZERO;
    a.ticks(1);
    let player = a.player;
    combat::hurt_mob(
        a.world(),
        spider,
        combat::Hit {
            damage: 1.0,
            cause: ActorDamageCause::EntityAttack,
            attacker: Some(player),
            by_player: true,
            knockback_from: Some(DVec3::new(12.5, SURFACE, 12.5)),
            knockback_power: KnockbackPower::DEFAULT,
        },
    );
    // The knockback's own rise.
    a.ticks(1);
    let mut last = a.feet(spider).y;
    for _ in 0..30 {
        if a.world().get::<OnGround>(spider).unwrap().0 {
            return false;
        }
        a.ticks(1);
        let now = a.feet(spider).y;
        if (now - last - 0.4).abs() < 1.0e-6 {
            return true;
        }
        last = now;
    }
    panic!("the spider stays in the air");
}

/// A spider that takes its target in mid-air cannot start its chase there,
/// so its leap goal gets its turn, though the melee goal outranks it: as
/// every spider that leapt on BDS 1.26.51 (`ai/testdata/bds-1.26.51-spider.json`).
/// One that starts its chase on the ground never leaps.
#[test]
fn a_spider_leaps_when_it_takes_its_target_in_mid_air() {
    for identifier in ["minecraft:spider", "minecraft:cave_spider"] {
        let leapt = (400..420)
            .filter(|&seed| leaps_when_knocked_up(identifier, seed))
            .count();
        assert!(leapt >= 6, "{identifier}: {leapt} of 20 leapt");
    }

    let mut a = floor(420, Difficulty::Normal, GameMode::Survival);
    let spider = a.adult("minecraft:spider", DVec3::new(4.5, SURFACE, 12.5));
    let player = a.player;
    let mut last = a.feet(spider).y;
    let mut chased = false;
    for _ in 0..120 {
        *a.world().get_mut::<Health>(player).unwrap() = Health::new(1_000.0);
        a.ticks(1);
        let now = a.feet(spider).y;
        assert!((now - last - 0.4).abs() > 1.0e-6, "a chasing spider leapt");
        last = now;
        chased |= a.world().get::<AttackTarget>(spider).is_some();
    }
    assert!(chased, "the spider never took the player");
}

/// Powder snow puts a burning mob out and melts under it, unless mobs may not
/// change the world.
#[test]
fn a_burning_mob_goes_out_in_powder_snow_and_melts_it() {
    use crate::entity::mob::combat::fire::{ignite, is_burning};
    use crate::entity::systems::BlockSource;
    use crate::world::rules::GameRules;
    for griefing in [true, false] {
        let mut a = floor(3, Difficulty::Normal, GameMode::Creative);
        a.world().resource_mut::<GameRules>().mob_griefing = griefing;
        bury(&mut a, "minecraft:powder_snow");
        let pig = still(&mut a, "minecraft:pig", GROUND);
        ignite(a.world(), pig, 200);
        assert!(is_burning(a.world(), pig));
        hold(&mut a, pig, GROUND, 2);
        assert!(!is_burning(a.world(), pig));
        let left = a.world().block_at(IVec3::new(0, 64, 0));
        let snow = left == Some(block("minecraft:powder_snow"));
        assert_eq!(snow, !griefing);
    }
}
