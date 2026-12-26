//! The evoker: its fangs near and far, their bite, its vexes and the sheep
//! it recolours, against `mob/ai/testdata/bds-1.26.71-evoker.json` (BDS 1.26.71,
//! `docs/research/illagers-bds-1.26.71.md`).

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::DataItemEntryPayload;
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use serde_json::Value;

use super::facets::{Arena, SURFACE, arena, block, floor};
use super::hostile::native;
use super::raiders::{EVOKER, GROUND, VINDICATOR, data, health, still, tough_player, without};
use crate::entity::components::{
    ActiveEffect, EffectType, GameMode, Health, Position, Rotation, RuntimeId, Velocity,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::effects::give;
use crate::entity::evocation_fang::{
    EvocationFang, FANG_BITE_TICK, FANG_LIFE, add_actor_packet, spawn_fang,
};
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::spell::SummonedBy;
use crate::entity::mob::components::color::{ActorColor, color_of, set_color};
use crate::entity::mob::components::{
    AvoidMobTypeGoal, DamageOverTime, RandomStrollGoal, SummonEntityGoal, Timer,
};
use crate::entity::{evocation_fang, guardian_ghost};
use crate::world::rules::{Difficulty, GameRules};

const VEX: &str = "minecraft:vex";
/// Ticks a fang is said to stay (1.1 s).
const TOLD_LIFE: u64 = 22;

fn recorded() -> Value {
    serde_json::from_str(include_str!("../ai/testdata/bds-1.26.71-evoker.json")).unwrap()
}

fn rows<'a>(recording: &'a Value, what: &str) -> &'a [Value] {
    recording[what].as_array().unwrap()
}

fn place(value: &Value) -> DVec3 {
    let at = |axis: usize| value[axis].as_f64().unwrap();
    DVec3::new(at(0), at(1), at(2))
}

/// An evoker of the vanilla definition that stays at `at`, blocks from the middle of the
/// arena's floor, and does nothing but cast.
fn caster(a: &mut Arena, at: DVec3) -> Entity {
    let mob = a.adult(EVOKER, CORNER + at);
    without::<AvoidMobTypeGoal>(a, mob);
    without::<RandomStrollGoal>(a, mob);
    mob
}

/// The corner the recorded places count from.
const CORNER: DVec3 = DVec3::new(0.0, SURFACE, 0.0);

fn put(a: &mut Arena, mob: Entity, at: DVec3) {
    a.world().get_mut::<Position>(mob).unwrap().0 = CORNER + at;
    a.world().get_mut::<Velocity>(mob).unwrap().0 = DVec3::ZERO;
}

fn vexes(a: &mut Arena) -> Vec<Entity> {
    let world = a.world();
    world
        .query::<(Entity, &MobKind)>()
        .iter(world)
        .filter(|(_, kind)| &*kind.0.identifier == VEX)
        .map(|(vex, _)| vex)
        .collect()
}

/// Every fang now standing: its feet and the tick it rose on.
fn fangs(a: &mut Arena) -> Vec<(Entity, DVec3, u64)> {
    let world = a.world();
    world
        .query::<(Entity, &EvocationFang, &Position)>()
        .iter(world)
        .map(|(entity, fang, position)| (entity, position.0, fang.spawned_tick))
        .collect()
}

fn casting(a: &mut Arena, mob: Entity) -> bool {
    let flags = a.world().get::<ActorFlags>(mob).unwrap();
    flags.get(actor_flags::CASTING).unwrap()
}

/// An evoker that keeps only the spells `keep` picks by index and stays put,
/// `distance` east of a survival player who cannot die.
fn duel(seed: u64, distance: f64, keep: impl Fn(usize) -> bool) -> (Arena, Entity) {
    let mut a = floor(seed, Difficulty::Normal, GameMode::Survival);
    tough_player(&mut a);
    a.move_player(GROUND);
    let mob = a.adult(EVOKER, GROUND + DVec3::X * distance);
    without::<AvoidMobTypeGoal>(&mut a, mob);
    without::<RandomStrollGoal>(&mut a, mob);
    let world = a.world();
    let mut goal = world.get::<SummonEntityGoal>(mob).unwrap().clone();
    goal.spells = goal
        .spells
        .iter()
        .enumerate()
        .filter(|(index, _)| keep(*index))
        .map(|(_, spell)| spell.clone())
        .collect();
    world.entity_mut(mob).insert(goal);
    (a, mob)
}

/// Tick until the first cast begins, then `ticks` more; every fang that
/// rises: ticks since the cast began, and where.
fn cast(a: &mut Arena, mob: Entity, ticks: u64) -> Vec<(u64, DVec3)> {
    let began = (0..60).any(|_| {
        a.ticks(1);
        casting(a, mob)
    });
    assert!(began, "no spell was cast");
    let mut seen = std::collections::HashSet::new();
    let mut risen = Vec::new();
    for since in 1..=ticks {
        a.ticks(1);
        for (fang, at, _) in fangs(a) {
            if seen.insert(fang) {
                risen.push((since, at));
            }
        }
    }
    risen
}

/// `behavior.summon_entity`: every fang of the recorded casts, in its tick and at its
/// place: the rings around the evoker at a villager within 3 blocks, the line farther
/// away, aside, up and down, and over ground of every height behind the villager. Where
/// a place falls on the edge of a block BDS rounds it one way or the other; ours is one
/// of the casts recorded for the scene.
#[test]
fn fangs_rise_where_and_when_they_do_on_bds() {
    let recording = recorded();
    let casts = rows(&recording, "casts");
    let mut scenes: Vec<&str> = casts.iter().map(|c| c["scene"].as_str().unwrap()).collect();
    scenes.dedup();
    scenes.sort_unstable();
    scenes.dedup();
    assert!(scenes.len() >= 19, "{scenes:?}");
    for scene in scenes {
        let of_scene: Vec<&Value> = casts.iter().filter(|c| c["scene"] == scene).collect();
        let heights: Vec<(i32, f64)> = of_scene[0]["ground"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| (row[0].as_i64().unwrap() as i32, row[1].as_f64().unwrap()))
            .collect();
        let (air, stone) = (block("minecraft:air"), block("minecraft:stone"));
        let slab = block("minecraft:smooth_stone_slab");
        let mut a = arena(362, Difficulty::Normal, GameMode::Creative, move |pos| {
            let (_, height) = *heights.iter().find(|(x, _)| *x == pos.x)?;
            if !(-1..=1).contains(&pos.z) {
                return None;
            }
            let y = pos.y - SURFACE as i32;
            match y {
                0 if height == 0.5 => Some(slab),
                0.. if f64::from(y) < height => Some(stone),
                ..0 if f64::from(y) >= height => Some(air),
                ..0 => Some(stone),
                _ => None,
            }
        });
        a.move_player(DVec3::new(0.5, SURFACE, 40.5));
        let (own, its) = (
            place(&of_scene[0]["evoker"]),
            place(&of_scene[0]["villager"]),
        );
        let villager = still(&mut a, "minecraft:villager_v2", CORNER + its);
        let mob = caster(&mut a, own);
        let mut goal = a.world().get::<SummonEntityGoal>(mob).unwrap().clone();
        goal.spells = goal.spells[..2].into();
        a.world().entity_mut(mob).insert(goal);
        let mut began = None;
        let mut seen = std::collections::HashSet::new();
        let mut risen: Vec<(u64, [i64; 3])> = Vec::new();
        for tick in 0..120u64 {
            put(&mut a, mob, own);
            put(&mut a, villager, its);
            a.ticks(1);
            for (fang, at, _) in fangs(&mut a) {
                if seen.insert(fang) {
                    let first = *began.get_or_insert(tick);
                    risen.push((tick - first, thousandths(at - CORNER)));
                }
            }
        }
        risen.sort_unstable();
        // The recorded hall was narrower than the line that goes aside.
        let aside = scene == "villager aside, far";
        let bds: Vec<Vec<(u64, [i64; 3])>> = of_scene
            .iter()
            .map(|cast| {
                let mut fangs: Vec<_> = cast["fangs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| {
                        let at = DVec3::new(
                            row[1].as_f64().unwrap(),
                            row[2].as_f64().unwrap(),
                            row[3].as_f64().unwrap(),
                        );
                        (row[0].as_u64().unwrap(), thousandths(at))
                    })
                    .collect();
                fangs.sort_unstable();
                fangs
            })
            .collect();
        let same = bds
            .iter()
            .any(|cast| *cast == risen || aside && risen.starts_with(cast));
        assert!(same, "{scene}: {risen:?}\nBDS: {bds:?}");
    }
}

fn thousandths(at: DVec3) -> [i64; 3] {
    (at * 1000.0).round().to_array().map(|n| n as i64)
}

/// `cast_duration`, `cooldown_time`: from the first fang or vex of a cast to that of the
/// next one, for each pair of spells. The gaps BDS had fewer than ten times are casts
/// that something else cut short.
#[test]
fn an_evoker_rests_between_its_spells_as_on_bds() {
    let recording = recorded();
    let often = |row: &&Value| row[2].as_u64().unwrap() >= 10;
    let bds: std::collections::BTreeSet<(String, u64)> = rows(&recording, "gaps")
        .iter()
        .filter(often)
        .map(|row| {
            let ticks = row[1].as_str().unwrap().parse().unwrap();
            (row[0].as_str().unwrap().to_owned(), ticks)
        })
        .collect();
    assert_eq!(bds.len(), 4);
    let mut a = floor(361, Difficulty::Normal, GameMode::Creative);
    let its = DVec3::new(9.5, 0.0, 0.5);
    let villager = still(&mut a, "minecraft:villager_v2", CORNER + its);
    let own = DVec3::new(0.5, 0.0, 0.5);
    let mob = caster(&mut a, own);
    let mut last: Option<(&str, u64)> = None;
    let mut biting = false;
    let mut ours = std::collections::BTreeSet::new();
    for tick in 0..12_000u64 {
        put(&mut a, mob, own);
        put(&mut a, villager, its);
        a.world().get_mut::<Health>(villager).unwrap().current = 20.0;
        a.ticks(1);
        let summoned = vexes(&mut a);
        let came = if summoned.is_empty() {
            let there = !fangs(&mut a).is_empty();
            let first = there && !biting;
            biting = there;
            first.then_some("fangs")
        } else {
            for vex in summoned {
                a.world().despawn(vex);
            }
            Some("vexes")
        };
        if let Some(came) = came {
            if let Some((before, since)) = last {
                ours.insert((format!("{before} to {came}"), tick - since));
            }
            last = Some((came, tick));
        }
    }
    assert_eq!(ours, bds);
}

/// Each step's height range moves with the villager, its direction does not (BDS: one
/// that was lifted or moved aside after the fourth fang).
#[test]
fn a_line_keeps_its_way_when_the_target_steps_aside() {
    let (mut a, mob) = duel(364, 8.0, |index| index < 2);
    let from = a.feet(mob);
    let mut risen = cast(&mut a, mob, 24);
    a.move_player(GROUND + DVec3::Z * 6.0);
    for _ in 0..14 {
        a.ticks(1);
        risen.extend(fangs(&mut a).into_iter().map(|(_, at, tick)| (tick, at)));
    }
    assert!(risen.iter().all(|(_, at)| at.z == 0.0), "{risen:?}");
    assert!(risen.iter().any(|(_, at)| at.x < from.x - 17.0));
}

/// What a line bites beside it, above it and whom it spares, and for how much: each
/// recorded victim in the jaws of one fang.
#[test]
fn a_fang_bites_whom_it_bites_on_bds() {
    let recording = recorded();
    let victims = rows(&recording, "victims");
    assert!(victims.len() > 40);
    for row in victims {
        let (label, kind) = (row[0].as_str().unwrap(), row[1].as_str().unwrap());
        let mut a = floor(363, Difficulty::Normal, GameMode::Creative);
        let evoker = still(&mut a, EVOKER, GROUND + DVec3::X * 12.0);
        let at = place(&row[2]);
        let victim = still(&mut a, &format!("minecraft:{kind}"), CORNER + at);
        if label.ends_with("resistance") {
            give(
                a.world(),
                victim,
                EffectType::RESISTANCE,
                ActiveEffect::new(1, 1_000),
            );
        }
        let full = health(&mut a, victim);
        spawn_fang(a.world(), Some(evoker), CORNER, 0.0, TOLD_LIFE);
        for tick in 0..FANG_LIFE {
            put(&mut a, victim, at);
            a.ticks(1);
            if tick < FANG_BITE_TICK {
                assert_eq!(health(&mut a, victim), full, "{label}: too early");
            }
        }
        let lost = f64::from(full - health(&mut a, victim));
        let bds = row[3].as_f64().unwrap();
        assert!((lost - bds).abs() < 1e-3, "{label}: {lost}, BDS {bds}");
    }
}

/// A fang of nobody's (`/summon`) bites an illager too, as every one of 15 on BDS did.
#[test]
fn a_fang_of_nobody_bites_illagers() {
    let mut a = floor(370, Difficulty::Normal, GameMode::Creative);
    let vindicator = still(&mut a, VINDICATOR, GROUND);
    let full = health(&mut a, vindicator);
    evocation_fang::summon(a.world(), GROUND, 0.0);
    a.ticks(5);
    assert_eq!(full - health(&mut a, vindicator), 6.0);
}

/// The fang: 6 magic damage once, 2 ticks after it rose, to a player, a cow and its
/// evoker's vex in its jaws, none to its evoker or a vindicator; gone after 10 ticks,
/// and its viewers are told that it comes, bites and goes.
#[test]
fn a_fang_bites_once_and_leaves() {
    let mut a = floor(363, Difficulty::Normal, GameMode::Survival);
    let player = tough_player(&mut a);
    a.move_player(GROUND);
    let evoker = still(&mut a, EVOKER, GROUND + DVec3::X * 0.4);
    let vindicator = still(&mut a, VINDICATOR, GROUND + DVec3::Z * 0.4);
    let vex = still(&mut a, VEX, GROUND);
    let cow = still(&mut a, "minecraft:cow", GROUND);
    a.world().entity_mut(vex).insert(SummonedBy(evoker));
    let everyone = [player, cow, evoker, vindicator, vex];
    let before = everyone.map(|actor| health(&mut a, actor));
    a.packets();
    let fang = spawn_fang(a.world(), Some(evoker), GROUND, 0.0, TOLD_LIFE);
    let id = a.world().get::<RuntimeId>(fang).unwrap().0;
    let mut hurt_at = None;
    let mut gone_at = None;
    for tick in 0..30u64 {
        for mob in everyone.into_iter().skip(1) {
            if let Some(mut feet) = a.world().get_mut::<Position>(mob) {
                feet.0 = GROUND;
            }
        }
        a.ticks(1);
        if hurt_at.is_none() && health(&mut a, player) < before[0] {
            hurt_at = Some(tick);
        }
        if gone_at.is_none() && a.world().get_entity(fang).is_err() {
            gone_at = Some(tick);
        }
    }
    assert_eq!((hurt_at, gone_at), (Some(FANG_BITE_TICK), Some(FANG_LIFE)));
    let lost: Vec<f32> = everyone
        .iter()
        .zip(before)
        .map(|(&actor, before)| before - health(&mut a, actor))
        .collect();
    assert_eq!(lost, [6.0, 6.0, 0.0, 0.0, 6.0]);
    let packets = a.packets();
    let added = packets.iter().any(|packet| {
        matches!(packet, McpePacketData::AddActorPacket(add)
            if add.target_actor_id.actor_unique_id == id
                && &*add.actor_type == "minecraft:evocation_fang")
    });
    let removed = packets.iter().any(|packet| {
        matches!(packet, McpePacketData::RemoveActorPacket(remove)
            if remove.target_actor_id.actor_unique_id == id)
    });
    let snapped = packets.iter().any(|packet| {
        matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
            if &*sound.sound_event == "fang"
                && &*sound.actor_identifier == "minecraft:evocation_fang")
    });
    assert!(added && removed && snapped);
}

/// The fang's `AddActor` is BDS's summon but for the life and caster a
/// spell gives it.
#[test]
fn a_fangs_add_actor_matches_the_native_summon() {
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.51/operator/summons/evocation_fang.bin"
    ));
    let mut a = floor(364, Difficulty::Normal, GameMode::Creative);
    let fang = spawn_fang(a.world(), None, GROUND, 0.0, TOLD_LIFE);
    assert_eq!(data(&mut a, fang, ids::DATA_LIFETIME_TICKS), Some(22));
    let world = a.world();
    let mut ours = add_actor_packet(
        1,
        GROUND,
        world.get::<Rotation>(fang).unwrap(),
        world.get::<EntityMetadata>(fang).unwrap(),
    );
    for entry in &mut ours.actor_data.data {
        if let DataItemEntryPayload::DataItemIntPayload(row) = &mut entry.payload
            && entry.id == ids::DATA_LIFETIME_TICKS
        {
            row.value = -1;
        }
    }
    assert_eq!(ours.actor_type, native.actor_type);
    assert_eq!(ours.actor_data, native.actor_data);
    assert_eq!(ours.attributes_list, native.attributes_list);
    assert_eq!(ours.velocity, native.velocity);
    assert_eq!(ours.rotation, native.rotation);
}

/// `/summon`: a fang nobody casts has BDS's actor data as it is, and stands for
/// the ten ticks it stood on BDS.
#[test]
fn a_summoned_fang_leaves_after_ten_ticks_as_on_bds() {
    let mut a = floor(365, Difficulty::Normal, GameMode::Creative);
    let stood = heights("evocation_fang");
    let fang = evocation_fang::summon(a.world(), GROUND, 0.0);
    assert_eq!(data(&mut a, fang, ids::DATA_LIFETIME_TICKS), Some(-1));
    for stands in &stood[1..] {
        a.ticks(1);
        assert_eq!(a.world().get_entity(fang).is_ok(), stands.is_some());
    }
}

/// The heights BDS's summoned `actor` had, tick by tick.
fn heights(actor: &str) -> Vec<Option<f64>> {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../testdata/bds-1.26.51-ghost-and-fang.json"
    ))
    .unwrap();
    serde_json::from_value(fixture[actor].clone()).unwrap()
}

/// The ghost of an elder guardian: BDS's `AddActor`, and half a block up a tick.
#[test]
fn a_summoned_ghost_looks_and_rises_as_on_bds() {
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.51/operator/summons/elder_guardian_ghost.bin"
    ));
    let mut a = floor(366, Difficulty::Normal, GameMode::Creative);
    let ghost = guardian_ghost::spawn(a.world(), GROUND, 0.0);
    let world = a.world();
    let ours = guardian_ghost::add_actor_packet(
        1,
        GROUND,
        world.get::<Rotation>(ghost).unwrap(),
        world.get::<EntityMetadata>(ghost).unwrap(),
    );
    assert_eq!(ours.actor_type, native.actor_type);
    assert_eq!(ours.actor_data, native.actor_data);
    assert_eq!(ours.attributes_list, native.attributes_list);
    assert_eq!(ours.velocity, native.velocity);
    for height in heights("elder_guardian_ghost").into_iter().flatten() {
        a.ticks(1);
        let feet = a.world().get::<Position>(ghost).expect("the ghost").0;
        assert_eq!(feet - GROUND, DVec3::Y * (height - 20.0));
    }
    let added = a.packets().iter().any(|packet| {
        matches!(packet, McpePacketData::AddActorPacket(add)
            if &*add.actor_type == guardian_ghost::IDENTIFIER)
    });
    assert!(added, "nobody saw it");
    a.world().get_mut::<Position>(ghost).unwrap().0.y = 400.0;
    a.ticks(2);
    assert!(a.world().get_entity(ghost).is_err(), "it rises for ever");
}

/// The vexes: three beside the evoker five seconds into the cast, its own
/// and running down (their damage timer), and none more once eight are
/// around it.
#[test]
fn an_evoker_summons_three_vexes_of_its_own() {
    let (mut a, mob) = duel(365, 8.0, |index| index == 2);
    cast(&mut a, mob, 99);
    assert!(vexes(&mut a).is_empty());
    a.ticks(1);
    let summoned = vexes(&mut a);
    assert_eq!(summoned.len(), 3);
    let id = a.world().get::<RuntimeId>(mob).unwrap().0;
    for &vex in &summoned {
        let world = a.world();
        assert_eq!(world.get::<SummonedBy>(vex), Some(&SummonedBy(mob)));
        assert!(world.get::<Timer>(vex).is_some() || world.get::<DamageOverTime>(vex).is_some());
        assert_eq!(data(&mut a, vex, ids::OWNER), Some(id));
    }
}

/// `summon_cap`: with so many vexes around it an evoker summons three more or casts
/// something else. BDS counts once for all three: seven and three are ten.
#[test]
fn an_evoker_summons_no_vexes_past_its_cap() {
    for row in rows(&recorded(), "vexes among") {
        let (there, far) = (row[0].as_u64().unwrap(), row[1].as_f64().unwrap());
        let came: Vec<u64> = serde_json::from_value(row[2].clone()).unwrap();
        let (mut a, mob) = duel(366, 8.0, |index| index == 2);
        for _ in 0..there {
            let feet = a.feet(mob) + DVec3::Z * far;
            still(&mut a, VEX, feet);
        }
        let mut most = there as usize;
        for _ in 0..160 {
            a.ticks(1);
            most = most.max(vexes(&mut a).len());
        }
        let ours = (most > there as usize).then(|| most as u64 - there);
        assert_eq!(ours, came.first().copied(), "{there} vexes {far} away");
    }
}

/// Vexes stand on the ground as fangs do: one up on a block, one down in a pit.
#[test]
fn vexes_come_where_they_do_on_bds() {
    let (air, stone) = (block("minecraft:air"), block("minecraft:stone"));
    let mut a = arena(
        371,
        Difficulty::Normal,
        GameMode::Creative,
        move |pos| match (pos.x, pos.y, pos.z) {
            (1, 64, -1..=1) => Some(stone),
            (-1..=0, 63, 1..=2) => Some(air),
            (-1..=0, 62, 1..=2) => Some(stone),
            _ => None,
        },
    );
    a.move_player(DVec3::new(0.5, SURFACE, 40.5));
    let (own, its) = (DVec3::new(0.5, 0.0, 0.5), DVec3::new(18.5, 0.0, 0.5));
    let villager = still(&mut a, "minecraft:villager_v2", CORNER + its);
    let mob = caster(&mut a, own);
    let mut goal = a.world().get::<SummonEntityGoal>(mob).unwrap().clone();
    goal.spells = goal.spells[2..].into();
    a.world().entity_mut(mob).insert(goal);
    let came = (0..160).find_map(|_| {
        put(&mut a, mob, own);
        put(&mut a, villager, its);
        a.ticks(1);
        let vexes = vexes(&mut a);
        (!vexes.is_empty()).then_some(vexes)
    });
    let mut places: Vec<[i64; 3]> = came
        .unwrap()
        .into_iter()
        .map(|vex| thousandths(a.feet(vex) - CORNER))
        .collect();
    places.sort_unstable();
    let recording = recorded();
    let bds = rows(&recording, "vexes on uneven ground")
        .iter()
        .map(|cast| {
            let cast = cast.as_array().unwrap().iter();
            cast.map(|at| thousandths(place(at))).collect::<Vec<_>>()
        });
    // Two of the three places fall on the edge between x -1 and 0, and stand on either
    // side of it.
    let same = |one: &[i64; 3], other: &[i64; 3]| {
        one[1..] == other[1..] && (one[0] == other[0] || one[0].max(other[0]) == 0)
    };
    let found = bds.into_iter().any(|cast| {
        cast.len() == places.len() && cast.iter().all(|at| places.iter().any(|our| same(at, our)))
    });
    assert!(found, "{places:?}");
}

/// `behavior.send_event`: with no one to fight, an evoker turns the blue
/// sheep beside it red two seconds into its spell, and leaves a green one.
#[test]
fn an_evoker_turns_a_blue_sheep_red() {
    const BLUE: u8 = 11;
    const GREEN: u8 = 13;
    const RED: u8 = 14;
    let mut a = floor(367, Difficulty::Normal, GameMode::Creative);
    let mob = a.adult(EVOKER, GROUND);
    let sheep = [BLUE, GREEN].map(|colour| {
        let at = GROUND + DVec3::X * f64::from(colour - 8);
        let sheep = still(&mut a, "minecraft:sheep", at);
        set_color(&mut a.world().entity_mut(sheep), ActorColor(colour));
        sheep
    });
    let began = (0..60).any(|_| {
        a.ticks(1);
        casting(&mut a, mob)
    });
    assert!(began);
    a.ticks(39);
    assert_eq!(color_of(a.world(), sheep[0]), Some(BLUE), "too early");
    a.ticks(2);
    assert_eq!(color_of(a.world(), sheep[0]), Some(RED));
    a.ticks(300);
    assert_eq!(color_of(a.world(), sheep[1]), Some(GREEN));
}

/// A sheep that is dyed blue again turns red every 160 ticks, whether `mobGriefing` is on
/// or off, also behind a wall and 15.9 blocks away, and not 16.1 away.
#[test]
fn an_evoker_turns_sheep_as_often_as_on_bds() {
    let recording = recorded();
    for scene in rows(&recording, "sheep") {
        let ticks: Vec<u64> = serde_json::from_value(scene["ticks"].clone()).unwrap();
        assert!(ticks.windows(2).all(|pair| pair[1] - pair[0] == 160));
    }
    assert_eq!(rows(&recording, "sheep")[0]["griefing"][0][1], false);
    let stone = block("minecraft:stone");
    for (far, griefing, wall) in [
        (5.0, true, false),
        (5.0, false, false),
        (5.0, true, true),
        (15.9, true, false),
        (16.1, true, false),
    ] {
        let mut a = arena(369, Difficulty::Normal, GameMode::Creative, move |pos| {
            (wall && pos.x == 3 && (64..70).contains(&pos.y)).then_some(stone)
        });
        a.move_player(DVec3::new(0.5, SURFACE, 40.5));
        let (own, its) = (DVec3::new(0.5, 0.0, 0.5), DVec3::new(0.5 + far, 0.0, 0.5));
        a.world().resource_mut::<GameRules>().mob_griefing = griefing;
        let mob = caster(&mut a, own);
        let mut sheep = blue_sheep(&mut a, CORNER + its);
        let mut turned = Vec::new();
        for tick in 0..500u64 {
            put(&mut a, mob, own);
            put(&mut a, sheep, its);
            a.ticks(1);
            if color_of(a.world(), sheep) == Some(14) {
                if turned.last().is_none_or(|last| tick - last > 25) {
                    turned.push(tick);
                }
                // The next one comes when the cast is over: without a target that ends.
                if turned.last() == Some(&(tick - 25)) {
                    a.world().despawn(sheep);
                    sheep = blue_sheep(&mut a, CORNER + its);
                }
            }
        }
        let case = format!("{far} away, griefing {griefing}, wall {wall}: {turned:?}");
        if far > 16.0 {
            assert!(turned.is_empty(), "{case}");
        } else {
            assert_eq!(turned.len(), 3, "{case}");
            assert!(
                turned.windows(2).all(|pair| pair[1] - pair[0] == 160),
                "{case}"
            );
        }
    }
}

/// A sheep that turned red once and is dyed blue again stays blue here (the parity row
/// tells why), so each is a new one.
fn blue_sheep(a: &mut Arena, feet: DVec3) -> Entity {
    let sheep = still(a, "minecraft:sheep", feet);
    set_color(&mut a.world().entity_mut(sheep), ActorColor(11));
    sheep
}

/// Of three blue sheep it takes any: BDS each of them within eight spells, the nearest
/// twice, not first.
#[test]
fn an_evoker_takes_any_sheep_in_reach() {
    let picks: Vec<usize> =
        serde_json::from_value(recorded()["which of three sheep"].clone()).unwrap();
    assert!((0..3).all(|sheep| picks.contains(&sheep)) && picks[0] != 0);
    let mut a = floor(372, Difficulty::Normal, GameMode::Creative);
    let own = DVec3::new(0.5, 0.0, 0.5);
    let mob = caster(&mut a, own);
    let places = [3.0, 6.0, 9.0].map(|far| GROUND + DVec3::X * far);
    let mut flock = places.map(|at| blue_sheep(&mut a, at));
    let mut taken = [0; 3];
    for _ in 0..160 * 24 {
        for (index, sheep) in flock.iter_mut().enumerate() {
            if color_of(a.world(), *sheep) == Some(14) {
                taken[index] += 1;
                a.world().despawn(*sheep);
                *sheep = blue_sheep(&mut a, places[index]);
            }
        }
        put(&mut a, mob, own);
        a.ticks(1);
    }
    assert!(taken.iter().sum::<i32>() >= 23, "{taken:?}");
    // One of three misses 24 even draws once in 17,000 times.
    assert!(taken.iter().all(|&n| n > 0), "{taken:?}");
}

/// What a client is told of an evoker that has a sheep to turn and a villager to fight:
/// the spell at the sheep is dropped for the first fangs, and each cast shows its colour
/// and sounds as BDS's did, a step's own sound at the start and when it comes.
#[test]
fn an_evokers_casts_look_and_sound_as_on_bds() {
    let recording = recorded();
    let told = rows(&recording, "told of an evoker with a sheep and a villager");
    let after = |colour: i64| -> Vec<&str> {
        let casts = told.iter().position(|row| row[1] == colour).unwrap();
        let sounds = told[casts + 1..].iter();
        sounds
            .take_while(|row| row[0] == "sound")
            .map(|row| row[1].as_str().unwrap())
            .collect()
    };
    const FANGS: i64 = -10_072_743;
    const VEXES: i64 = -5_000_244;
    const SHEEP: i64 = -5_013_453;
    let mut a = floor(373, Difficulty::Normal, GameMode::Creative);
    let own = DVec3::new(0.5, 0.0, 0.5);
    // Out of the way of the fangs.
    let beside = GROUND + DVec3::Z * 5.0;
    let mut sheep = blue_sheep(&mut a, beside);
    let villager = still(&mut a, "minecraft:villager_v2", GROUND + DVec3::X * 9.0);
    let mob = caster(&mut a, own);
    let id = a.world().get::<RuntimeId>(mob).unwrap().0;
    let mut heard: std::collections::HashMap<i64, Vec<String>> = Default::default();
    a.packets();
    for _ in 0..3_000 {
        if color_of(a.world(), sheep) == Some(14) {
            a.world().despawn(sheep);
            sheep = blue_sheep(&mut a, beside);
        }
        a.world().get_mut::<Health>(villager).unwrap().current = 20.0;
        put(&mut a, mob, own);
        let was = casting(&mut a, mob);
        a.ticks(1);
        let sounds: Vec<String> = a
            .packets()
            .iter()
            .filter_map(|packet| match packet {
                McpePacketData::LevelSoundEventPacket(sound) if sound.actor_unique_id == id => {
                    Some(sound.sound_event.to_string())
                }
                _ => None,
            })
            .filter(|sound| sound.starts_with("cast") || sound.starts_with("prepare"))
            .collect();
        for vex in vexes(&mut a) {
            a.world().despawn(vex);
        }
        if !was && casting(&mut a, mob) {
            let colour = data(&mut a, mob, ids::DATA_SPELL_CASTING_COLOR).unwrap();
            heard.entry(colour).or_insert(sounds);
        }
    }
    for colour in [FANGS, VEXES, SHEEP] {
        assert_eq!(heard[&colour], after(colour), "{colour}");
    }
}

/// `behavior.avoid_mob_type`: between spells an evoker backs away from a
/// survival player beside it.
#[test]
fn an_evoker_keeps_away_from_its_target() {
    let mut a = floor(368, Difficulty::Normal, GameMode::Survival);
    tough_player(&mut a);
    a.move_player(GROUND);
    let mob = a.adult(EVOKER, GROUND + DVec3::X * 2.0);
    let farthest = (0..300).fold(0.0f64, |farthest, _| {
        a.ticks(1);
        farthest.max(a.feet(mob).distance(GROUND))
    });
    assert!(farthest > 5.0, "stayed within {farthest} blocks");
}
