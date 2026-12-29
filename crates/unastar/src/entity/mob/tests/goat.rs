//! The goat: its native AddActor, its ram, horns, long jump, falls, genes,
//! milk and saved record. The numbers BDS 1.26.51 gave (`sweep.py goat`) are
//! those written in `docs/research/tadpole-and-vex-bds-1.26.51.md`; the
//! recording they were read from is not committed.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use zuri_nbt::{NBTTag, encoding::LittleEndian, tag};

use super::facets::{Arena, SURFACE, block};
use super::hostile::{assert_add_actor_matches, native};
use super::rabbit::{adult_with_variant, breed, field, variant};
use crate::entity::components::{
    DroppedItem, GameMode, Health, ItemEntityStack, MainInventory, PhysicsBody,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::components::ram::TickRange;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{AttackCooldown, RamAttackGoal, RandomStrollGoal};
#[cfg(feature = "java-data")]
use crate::entity::mob::constants::HORN_BREAKING_BLOCKS;
use crate::entity::mob::life::genetics::Genes;
use crate::entity::mob::state::{AttackTarget, Dead};
use crate::entity::mob::*;
#[cfg(feature = "java-data")]
use crate::registry::BlockRegistry;

const GOAT: &str = "minecraft:goat";
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
const DEFAULT: i32 = 0;
const SCREAMER: i32 = 1;

fn flag(world: &World, mob: Entity, index: u32) -> bool {
    world.get::<ActorFlags>(mob).unwrap().get(index).unwrap()
}

fn horns(world: &World, goat: Entity) -> i32 {
    appearance_id(
        world.get::<EntityMetadata>(goat).unwrap(),
        ids::GOAT_HORN_COUNT,
    )
    .unwrap()
}

/// A goat of variant `kind` at `feet` that stands until it rams.
fn rammer(a: &mut Arena, feet: DVec3, kind: i32) -> Entity {
    let goat = adult_with_variant(a, GOAT, feet, kind);
    a.world().entity_mut(goat).remove::<RandomStrollGoal>();
    goat
}

/// Rams a second after the goat takes a target instead of its authored
/// cooldown.
fn hurry(a: &mut Arena, goat: Entity) {
    a.world().get_mut::<RamAttackGoal>(goat).unwrap().cooldown = TickRange { min: 20, max: 20 };
}

/// Tick until `RAM_ATTACK` is `up`; the ticks it took.
fn until_ramming(a: &mut Arena, goat: Entity, up: bool, limit: u32) -> u32 {
    for tick in 1..=limit {
        a.ticks(1);
        if flag(a.world(), goat, actor_flags::RAM_ATTACK) == up {
            return tick;
        }
    }
    panic!("RAM_ATTACK never became {up} in {limit} ticks");
}

#[test]
fn spawned_goat_add_actor_matches_native_summon() {
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.71/operator/summons/goat.bin"
    ));
    let mut a = field(1, GameMode::Creative, 1, |_| None);
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    let goat = adult_with_variant(&mut a, GOAT, feet, DEFAULT);
    assert_eq!(horns(a.world(), goat), 2);
    assert_add_actor_matches(a.world(), GOAT, goat, &native);
}

/// `behavior.ram_attack` as BDS's eight rams went: `RAM_ATTACK` 34 ticks
/// before the hit, the goat standing for the first 20, then up to 1.05
/// blocks a tick, 2 damage, the player thrown 2 blocks a tick and 0.4 up,
/// and the flag down on the tick after. The ram starts the attack cooldown.
#[test]
fn a_screaming_goat_rams_a_player_like_bds() {
    let mut a = field(20, GameMode::Survival, 1, |_| None);
    a.move_player(DVec3::new(-7.5, SURFACE, 0.5));
    let goat = rammer(&mut a, GROUND, SCREAMER);
    let waited = until_ramming(&mut a, goat, true, 400);
    assert!(waited >= 100, "its first cooldown is 5 to 15 seconds");

    let player = a.player;
    let health = |a: &mut Arena| a.world().get::<Health>(player).unwrap().current;
    let full = health(&mut a);
    a.packets();
    let lowered = a.feet(goat);
    let (mut fastest, mut hit) = (0.0f64, None);
    for tick in 1..=60u32 {
        let before = a.feet(goat);
        a.ticks(1);
        let moved = (a.feet(goat) - before).with_y(0.0).length();
        fastest = fastest.max(moved);
        if tick == 20 {
            let slid = a.feet(goat).distance(lowered);
            assert!(slid < 0.5, "moved {slid} with its head down");
        }
        if health(&mut a) < full {
            hit = Some(tick);
            break;
        }
    }
    let hit = hit.expect("the ram hits");
    assert!((33..=35).contains(&hit), "hit after {hit} ticks, BDS 34");
    assert!((1.0..1.15).contains(&fastest), "{fastest}, BDS 1.05");
    assert_eq!(full - health(&mut a), 2.0);
    let thrown: Vec<_> = a
        .packets()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::SetActorMotionPacket(p)
                if p.target_runtime_id.actor_runtime_id == 1 =>
            {
                Some(p.motion)
            }
            _ => None,
        })
        .collect();
    let [motion] = thrown.as_slice() else {
        panic!("one push, got {thrown:?}");
    };
    assert!((motion.x + 2.0).abs() < 0.01, "{motion:?}");
    assert!((motion.y - 0.4).abs() < 1.0e-6, "{motion:?}");
    assert_eq!(until_ramming(&mut a, goat, false, 2), 1);

    // BDS's goats rammed at most once in 600 ticks: the attack cooldown the
    // ram's `on_start` added keeps the goat from taking a target again.
    for _ in 0..450 {
        a.ticks(1);
        assert!(!flag(a.world(), goat, actor_flags::RAM_ATTACK));
        assert!(a.world().get::<AttackTarget>(goat).is_none());
    }
    let cooldown = a.world().get::<AttackCooldown>(goat).cloned().unwrap();
    let now = a.world().resource::<crate::ecs::TickCounter>().current;
    let left = cooldown.until_tick - now;
    assert!((100..=320).contains(&left), "{left} left of 600 to 800");
    a.world()
        .get_mut::<AttackCooldown>(goat)
        .unwrap()
        .until_tick = now;
    a.ticks(2);
    assert!(a.world().get::<AttackCooldown>(goat).is_none());
    a.ticks(40);
    assert!(a.world().get::<AttackTarget>(goat).is_some());
}

/// Every goat of BDS's `horn` items hopped the one-block wall between it
/// and the player and hit them.
#[test]
fn a_ramming_goat_hops_a_one_block_wall() {
    let stone = block("minecraft:stone");
    let mut a = field(21, GameMode::Survival, 1, |pos| {
        (pos.x == 3 && pos.y == 64 && pos.z.abs() <= 4).then_some(stone)
    });
    a.move_player(DVec3::new(1.5, SURFACE, 0.5));
    let goat = rammer(&mut a, DVec3::new(9.5, SURFACE, 0.5), SCREAMER);
    hurry(&mut a, goat);
    until_ramming(&mut a, goat, true, 400);
    until_ramming(&mut a, goat, false, 100);
    let player = a.player;
    assert!(a.world().get::<Health>(player).unwrap().current < 20.0);
}

/// A ram at a player who steps aside, into a wall of `wall` right behind
/// them: the goat horns that fell, by data value.
fn ram_wall(seed: u64, wall: &str, kind: i32, left: i32) -> (Vec<i16>, i32) {
    let state = block(wall);
    let mut a = field(seed, GameMode::Survival, 1, |pos| {
        (pos.x == 9 && (64..=66).contains(&pos.y) && pos.z.abs() <= 3).then_some(state)
    });
    a.move_player(DVec3::new(8.0, SURFACE, 0.5));
    let goat = rammer(&mut a, GROUND, kind);
    hurry(&mut a, goat);
    a.world()
        .get_mut::<EntityMetadata>(goat)
        .unwrap()
        .set_int(ids::GOAT_HORN_COUNT, left);
    until_ramming(&mut a, goat, true, 400);
    // The charge is aimed once the head has been down for 20 ticks.
    a.ticks(20);
    a.move_player(DVec3::new(8.0, SURFACE, 8.5));
    until_ramming(&mut a, goat, false, 60);
    let world = a.world();
    let dropped = world
        .query_filtered::<&ItemEntityStack, With<DroppedItem>>()
        .iter(world)
        .filter(|stack| stack.0.item_id() == "minecraft:goat_horn")
        .map(|stack| stack.0.damage)
        .collect();
    (dropped, horns(world, goat))
}

#[test]
fn a_ram_into_a_hard_block_costs_a_horn() {
    let (dropped, left) = ram_wall(22, "minecraft:oak_log", SCREAMER, 2);
    assert!(matches!(dropped[..], [4..=7]), "{dropped:?}");
    assert_eq!(left, 1);
    let (dropped, left) = ram_wall(23, "minecraft:stone", DEFAULT, 1);
    assert!(matches!(dropped[..], [0..=3]), "{dropped:?}");
    assert_eq!(left, 0);
    assert_eq!(
        ram_wall(24, "minecraft:stone", DEFAULT, 0),
        (vec![], 0),
        "no horn left to lose"
    );
    assert_eq!(ram_wall(25, "minecraft:glass", DEFAULT, 2), (vec![], 2));
}

/// The blocks that cost a horn are those of Java Edition's tag, and each is
/// a block here.
#[cfg(feature = "java-data")]
#[test]
fn horns_break_on_the_blocks_of_the_java_tag() {
    #[derive(serde::Deserialize)]
    struct Tag {
        values: Vec<String>,
    }
    let tag = |json: &str| serde_json::from_str::<Tag>(json).unwrap().values;
    let mut blocks = tag(include_str!(concat!(
        env!("UNASTAR_JAVA_DATA_DIR"),
        "/java_data/tags/block/snaps_goat_horn.json"
    )));
    let logs = blocks
        .iter()
        .position(|name| name == "#minecraft:overworld_natural_logs")
        .expect("the tag names the logs");
    blocks.remove(logs);
    blocks.extend(tag(include_str!(concat!(
        env!("UNASTAR_JAVA_DATA_DIR"),
        "/java_data/tags/block/overworld_natural_logs.json"
    ))));
    blocks.sort();
    let mut ours = HORN_BREAKING_BLOCKS;
    ours.sort();
    assert_eq!(blocks, ours);
    for name in ours {
        assert!(
            BlockRegistry::vanilla().get_by_name(name).is_some(),
            "{name}"
        );
    }
}

/// `damage_sensor` with `damage_modifier` -10: BDS's goats took 0, 0, 3
/// and 11 from falls of 8, 12, 16 and 24 blocks.
#[test]
fn a_goat_takes_ten_less_from_a_fall_like_bds() {
    for (blocks, taken) in [(8.0, 0.0), (12.0, 0.0), (16.0, 3.0), (24.0, 10.0)] {
        let mut a = field(26, GameMode::Creative, 1, |_| None);
        let goat = rammer(&mut a, GROUND + DVec3::Y * blocks, DEFAULT);
        let landed = (0..80).any(|_| {
            a.ticks(1);
            a.feet(goat).y == SURFACE
        });
        assert!(landed, "{blocks} blocks");
        let world = a.world();
        let lost = 10.0
            - world
                .get::<Health>(goat)
                .map_or(0.0, |h| h.current.max(0.0));
        assert_eq!(lost, taken, "{blocks} blocks");
        // 11 damage kills the 10 health goat.
        assert_eq!(world.get::<Dead>(goat).is_some(), blocks == 24.0);
    }
}

/// `behavior.jump_to_block` in BDS's stone well, three blocks deep: its
/// goats sat out the 30 to 60 second cooldown, then jumped out with
/// `JUMP_GOAL_JUMP` up for 24 and 27 ticks.
#[test]
fn a_goat_jumps_out_of_a_well() {
    let stone = block("minecraft:stone");
    let mut a = field(27, GameMode::Creative, 1, |pos| {
        let ring = pos.x.abs().max(pos.z.abs()) == 2;
        (ring && (64..=66).contains(&pos.y)).then_some(stone)
    });
    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    let goat = adult_with_variant(&mut a, GOAT, GROUND, DEFAULT);
    let (mut first, mut flown) = (None, 0);
    for tick in 1..=8000u32 {
        a.ticks(1);
        if flag(a.world(), goat, actor_flags::JUMP_GOAL_JUMP) {
            first.get_or_insert(tick);
            flown += 1;
            if flown == 3 {
                // `scale_factor`.
                let body = a.world().get::<PhysicsBody>(goat).unwrap();
                let (width, height) = (body.width, body.height);
                assert!((width - 0.54).abs() < 1.0e-6 && (height - 0.78).abs() < 1.0e-6);
            }
        } else if flown > 0 {
            break;
        }
    }
    assert!(first.expect("it jumps") >= 600, "{first:?}");
    assert!((10..=45).contains(&flown), "flew {flown} ticks");
    a.ticks(2);
    let width = a.world().get::<PhysicsBody>(goat).unwrap().width;
    assert!((width - 0.9).abs() < 1.0e-6, "{width}");
    let feet = a.feet(goat);
    let across = (feet.x - 0.5).abs().max((feet.z - 0.5).abs());
    assert!(
        feet.y == SURFACE + 3.0 || across > 2.5,
        "still in at {feet}"
    );
}

fn screamers(a: &mut Arena, parents: [Entity; 2], kids: u32) -> u32 {
    (0..kids)
        .filter(|_| {
            let kid = breed(a, parents);
            let screams = variant(a.world(), kid) == SCREAMER;
            a.world().despawn(kid);
            screams
        })
        .count() as u32
}

/// `minecraft:genetics`: 2 goats in 100 scream, and a kid does what its
/// parents do but for a mutation (2 % a time).
#[test]
fn goats_pass_their_scream_on() {
    let mut a = field(28, GameMode::Creative, 1, |_| None);
    let world = a.world();
    let born = (0..1500)
        .filter(|_| {
            let goat = spawn_mob(world, GOAT, GROUND, 0.0, SpawnCause::Spawned).unwrap();
            let screams = variant(world, goat) == SCREAMER;
            assert!(world.get::<RamAttackGoal>(goat).is_some());
            world.despawn(goat);
            screams
        })
        .count();
    assert!((12..=52).contains(&born), "{born} of 1500, 30 expected");

    let screaming = [(); 2].map(|()| rammer(&mut a, GROUND, SCREAMER));
    let count = screamers(&mut a, screaming, 60);
    assert!(count >= 52, "{count} of 60 kids of screamers scream");
    // A record without alleles still has what those gave the goat.
    for goat in screaming {
        assert!(a.world().entity_mut(goat).take::<Genes>().is_some());
    }
    let count = screamers(&mut a, screaming, 60);
    assert!(count >= 52, "{count} of 60 without saved alleles");
    for goat in screaming {
        a.world().despawn(goat);
    }
    let quiet = [(); 2].map(|()| rammer(&mut a, GROUND, DEFAULT));
    let count = screamers(&mut a, quiet, 60);
    assert!(count <= 8, "{count} of 60 kids of quiet goats scream");
}

#[test]
fn a_goat_gives_milk_with_its_own_sound() {
    for (kind, sound) in [(DEFAULT, "milk_suspiciously"), (SCREAMER, "milk.screamer")] {
        let mut a = field(29, GameMode::Survival, 1, |_| None);
        a.move_player(GROUND + DVec3::X * 2.0);
        let goat = adult_with_variant(&mut a, GOAT, GROUND, kind);
        a.hold("minecraft:bucket", 1);
        a.packets();
        a.interact(goat);
        let player = a.player;
        let held = a.world().get::<MainInventory>(player).unwrap();
        assert_eq!(held.0.item(0).unwrap().item_id(), "minecraft:milk_bucket");
        assert!(
            a.packets().iter().any(|packet| matches!(packet,
                McpePacketData::LevelSoundEventPacket(p) if &*p.sound_event == sound)),
            "{sound}"
        );
        // A kid has none.
        let kid = a.spawn(GOAT, GROUND, true);
        a.hold("minecraft:bucket", 1);
        a.interact(kid);
        let held = a.world().get::<MainInventory>(player).unwrap();
        assert_eq!(held.0.item(0).unwrap().item_id(), "minecraft:bucket");
    }
}

/// Save `goat`, take it out of the world and restore it from its record,
/// changed by `edit` first.
fn reload(a: &mut Arena, goat: Entity, edit: impl Fn(&mut HashMap<String, NBTTag>)) -> Entity {
    let world = a.world();
    let record = persistence::encode_for_tests(world, goat);
    let NBTTag::Compound(mut root) = NBTTag::read(&mut &record[..], LittleEndian).unwrap() else {
        panic!("a record is a compound");
    };
    edit(&mut root.0);
    let mut record = Vec::new();
    NBTTag::Compound(root)
        .write(&mut record, LittleEndian)
        .unwrap();
    world.despawn(goat);
    persistence::restore_mob(world, &record).unwrap()
}

/// `GoatHornCount`, `GeneArray` and `Variant`: a goat that lost a horn does
/// not grow it back by being unloaded, and keeps its alleles. Numbers a
/// record cannot have are brought into range.
#[test]
fn a_reloaded_goat_keeps_its_lost_horn_and_its_alleles() {
    let mut a = field(30, GameMode::Creative, 1, |_| None);
    let goat = rammer(&mut a, GROUND, SCREAMER);
    a.world()
        .get_mut::<EntityMetadata>(goat)
        .unwrap()
        .set_int(ids::GOAT_HORN_COUNT, 1);
    let genes = a.world().get::<Genes>(goat).unwrap().clone();
    let goat = reload(&mut a, goat, |_| {});
    assert_eq!(horns(a.world(), goat), 1);
    assert_eq!(variant(a.world(), goat), SCREAMER);
    assert_eq!(a.world().get::<Genes>(goat), Some(&genes));

    for (saved, kept) in [(0, 0), (1_000_000, 2), (-5, 0)] {
        let goat = rammer(&mut a, GROUND, DEFAULT);
        let goat = reload(&mut a, goat, |record| {
            record.insert("GoatHornCount".to_owned(), NBTTag::Int(saved.into()));
            // No such allele: the goat draws one that fits when it breeds.
            let pair = tag::Compound::builder()
                .with_int("MainAllele", 5000)
                .with_int("HiddenAllele", 1)
                .build();
            let genes = tag::List(vec![NBTTag::Compound(pair)]);
            record.insert("GeneArray".to_owned(), NBTTag::List(genes));
        });
        assert_eq!(horns(a.world(), goat), kept, "a record of {saved} horns");
        assert!(a.world().get::<Genes>(goat).is_none());
    }
    // A record from before horns were saved.
    let goat = rammer(&mut a, GROUND, DEFAULT);
    let goat = reload(&mut a, goat, |record| {
        record.remove("GoatHornCount");
    });
    assert_eq!(horns(a.world(), goat), 2);
}
