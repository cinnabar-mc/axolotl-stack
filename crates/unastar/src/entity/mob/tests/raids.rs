//! Raids: the omens that start one, its waves, what players see of it, how it
//! ends, and what raiders do when nobody is there to fight. How each raider
//! fights is in [`raiders`](super::raiders), [`illagers`](super::illagers),
//! [`evoker`](super::evoker) and [`witch`](super::witch).

use std::collections::HashSet;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacketData;
use jolyne::valentine::types::{
    EnumsBossEventUpdateType as BarEvent, EnumsMobEffectPacketPayloadEvent as MobEffectEvent,
};
use unastar_data::actor_components::body::ActorDamageCause;
use uuid::Uuid;
use valentine::bedrock::codec::BedrockCodec;

use super::drowned::summon;
use super::facets::{Arena, SURFACE, arena_of};
use super::pets::wait;
use super::rabbit::field;
use super::raiders::{GROUND, hit, still, tough_player, without};
use super::villager::{UNSKILLED, look, put, put_bed, villager};
use crate::ecs::resources::TickCounter;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    ActiveEffect, EffectType, Effects, GameMode, Health, Player, PlayerUuid, Position, Rotation,
    RuntimeEntityId,
};
use crate::entity::effects;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::combat::{hurt_mob, kill_mob};
use crate::entity::mob::components::NearestAttackableTargetGoal;
use crate::entity::mob::components::raider::{CelebrateGoal, CheerSurvivalGoal, MoveToVillageGoal};
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::raid::omen::RAID_OMEN_TICKS;
use crate::entity::mob::raid::{
    End, PAUSE_TICKS, Phase, QUIET_TICKS, Raider, Raids, begin, record, tick_raids,
};
use crate::entity::mob::state::Persistent;
use crate::entity::mob::village::alarm::Alarmed;
use crate::entity::mob::village::settlement::{Bounds, Member, VillageId, Villages};
use crate::entity::mob::*;
use crate::entity::projectile::firework::Rocket;
use crate::entity::riding::Riding;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords};
use crate::world::rules::Difficulty;

const BED: IVec3 = IVec3::new(2, 64, 2);

/// A village of one villager on a plain wide enough for a wave.
fn village(seed: u64, mode: GameMode) -> (Arena, VillageId, Entity) {
    let mut a = field(seed, mode, 5, |_| None);
    crate::world::clock::set_time(a.world(), 1_000);
    a.move_player(GROUND);
    put_bed(&mut a, BED);
    let resident = villager(&mut a, UNSKILLED, GROUND + DVec3::Z);
    look(&mut a, resident);
    let id = a.world().get::<Member>(resident).unwrap().village;
    (a, id, resident)
}

fn phase(a: &mut Arena, village: VillageId) -> Option<Phase> {
    let raids = a.world().get_resource::<Raids>()?;
    raids.on(village).map(|raid| raid.phase)
}

/// The next wave comes now.
fn next_wave(a: &mut Arena, village: VillageId) -> Vec<Entity> {
    let mut raids = a.world().resource_mut::<Raids>();
    let raid = raids.on_mut(village).expect("a raid");
    raid.phase = Phase::Gathering { left: 1, of: 1 };
    wait(a, 10, "a wave", |a| {
        phase(a, village) == Some(Phase::Fighting)
    });
    let raids = a.world().resource::<Raids>();
    raids.on(village).unwrap().raiders().to_vec()
}

fn effect(name: &str) -> EffectType {
    EffectType::from_name(name).unwrap()
}

fn has(a: &mut Arena, name: &str) -> bool {
    let player = a.player;
    a.world()
        .get::<Effects>(player)
        .is_some_and(|effects| effects.has(effect(name)))
}

/// An effect a player was sent (event, effect, level, particles, ticks), or the
/// picture of one (its effect).
#[derive(Debug, Clone, PartialEq)]
enum Shown {
    Effect(MobEffectEvent, i32, i32, bool, i32),
    Picture(u32),
}

fn shown(packet: &McpePacketData) -> Option<Shown> {
    match packet {
        McpePacketData::MobEffectPacket(effect) => Some(Shown::Effect(
            effect.event_id,
            effect.effect_id,
            effect.effect_amplifier,
            effect.show_particles,
            effect.effect_duration_ticks,
        )),
        McpePacketData::OnScreenTextureAnimationPacket(picture) => {
            Some(Shown::Picture(picture.effect_id))
        }
        _ => None,
    }
}

/// What BDS sent about `effect`, from its `raid/testdata/bds-raid-omens.json`:
/// up to its removal.
fn recorded(effect: EffectType) -> Vec<Shown> {
    #[derive(serde::Deserialize)]
    struct Recording {
        packets: Vec<(String, String)>,
    }
    let recording: Recording =
        serde_json::from_str(include_str!("../raid/testdata/bds-raid-omens.json")).unwrap();
    recording
        .packets
        .iter()
        .filter_map(|(name, hex)| {
            let bytes: Vec<u8> = (0..hex.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
                .collect();
            let bytes = bedrock_recordings::upgrade(&bytes).unwrap();
            let id = bytes.iter().position(|byte| byte & 0x80 == 0).unwrap() + 1;
            let mut payload = &bytes[id..];
            let packet = if name == "MobEffectPacket" {
                McpePacketData::MobEffectPacket(BedrockCodec::decode(&mut payload, ()).unwrap())
            } else {
                McpePacketData::OnScreenTextureAnimationPacket(
                    BedrockCodec::decode(&mut payload, ()).unwrap(),
                )
            };
            shown(&packet)
        })
        .filter(|shown| about(shown, effect))
        .collect()
}

/// Whether `shown` gives or pictures `effect`.
fn about(shown: &Shown, effect: EffectType) -> bool {
    match shown {
        Shown::Effect(event, id, ..) => *event == MobEffectEvent::Add && *id == i32::from(effect.0),
        Shown::Picture(id) => *id == u32::from(effect.0),
    }
}

/// What the player was sent about `effect` in `packets`.
fn sent(packets: &[McpePacketData], effect: EffectType) -> Vec<Shown> {
    packets
        .iter()
        .filter_map(shown)
        .filter(|shown| about(shown, effect))
        .collect()
}

/// Bad Omen turns into Raid Omen in a village, and a raid begins where that
/// runs out. Outside it stays, and milk keeps the raid away.
#[test]
fn bad_omen_brings_a_raid_to_a_village() {
    for (feet, milk, comes) in [
        (GROUND, false, true),
        (GROUND, true, false),
        (GROUND + DVec3::X * 60.0, false, false),
    ] {
        let (mut a, village, _) = village(71, GameMode::Creative);
        let player = a.player;
        a.move_player(feet);
        let omen = ActiveEffect::new(2, 120_000);
        effects::give(a.world(), player, effect("bad_omen"), omen);
        a.packets();
        a.ticks(3);
        let looms = feet == GROUND;
        let raid_omen = effect("raid_omen");
        let packets = a.packets();
        let heard: Vec<&str> = packets
            .iter()
            .filter_map(|packet| match packet {
                McpePacketData::LevelSoundEventPacket(sound) => Some(&*sound.sound_event),
                _ => None,
            })
            .filter(|sound| sound.starts_with("apply_effect"))
            .collect();
        let omens = ["apply_effect.bad_omen", "apply_effect.raid_omen"];
        assert_eq!(heard, omens[..if looms { 2 } else { 0 }]);
        let told = sent(&packets, raid_omen);
        assert_eq!(
            told,
            if looms {
                recorded(raid_omen)
            } else {
                Vec::new()
            }
        );
        assert_eq!(has(&mut a, "raid_omen"), looms);
        assert_eq!(has(&mut a, "bad_omen"), !looms);
        a.ticks(u64::from(RAID_OMEN_TICKS) / 2);
        assert_eq!(phase(&mut a, village), None, "not yet");
        if milk {
            effects::clear(a.world(), player);
        }
        a.ticks(u64::from(RAID_OMEN_TICKS) / 2 + 5);
        let gathers = matches!(phase(&mut a, village), Some(Phase::Gathering { .. }));
        assert_eq!(gathers, comes, "milk {milk}, at {feet}");
    }
}

/// An easy raid has three waves with a pause between them, all of them raiders
/// (`is_raider`) that go for the village. Whoever kills one is a Hero of the
/// Village when the last has fallen, and the bar comes and goes.
#[test]
fn a_village_that_beats_every_wave_has_a_hero() {
    let (mut a, village, _) = village(72, GameMode::Survival);
    let player = tough_player(&mut a);
    a.world()
        .entity_mut(player)
        .insert(PlayerUuid(Uuid::from_u128(1)));
    a.world().insert_resource(Difficulty::Easy);
    a.packets();
    assert!(begin(a.world(), BED));
    assert!(!begin(a.world(), BED), "one raid a village");
    a.ticks(5);
    for (wave, pillagers, vindicators, ravagers) in [(1, 4, 0, 0), (2, 3, 2, 0), (3, 3, 0, 1)] {
        let raiders = next_wave(&mut a, village);
        let mut came = [0; 3];
        for &raider in &raiders {
            let mob = a.world().entity(raider);
            assert!(mob.contains::<Raider>() && mob.contains::<MoveToVillageGoal>());
            assert!(mob.contains::<Persistent>());
            let kind = &*mob.get::<MobKind>().unwrap().0.identifier;
            came[0] += u32::from(kind == "minecraft:pillager");
            came[1] += u32::from(kind == "minecraft:vindicator");
            came[2] += u32::from(kind == "minecraft:ravager");
            let way = (a.feet(raider) - BED.as_dvec3()).with_y(0.0).length();
            // 32 to the side of the village and 6 to 26 beyond, in a corner more.
            assert!((33.0..78.0).contains(&way), "{way}");
        }
        let places: HashSet<IVec3> = raiders
            .iter()
            .map(|&raider| a.feet(raider).floor().as_ivec3())
            .collect();
        assert!(places.len() >= 3, "they stand apart: {places:?}");
        assert_eq!(came, [pillagers, vindicators, ravagers], "wave {wave}");
        if wave == 1 {
            // Long enough for the bar to be sent while they all live.
            a.ticks(20);
        }
        for raider in raiders {
            let blow = hit(10_000.0, ActorDamageCause::EntityAttack, Some(player));
            hurt_mob(a.world(), raider, blow);
        }
        a.ticks(u64::from(QUIET_TICKS) - 2);
        assert_eq!(phase(&mut a, village), Some(Phase::Fighting));
        a.ticks(3);
        assert_eq!(has(&mut a, "village_hero"), wave == 3, "after wave {wave}");
        match phase(&mut a, village) {
            Some(Phase::Gathering { of, .. }) => assert!(wave < 3 && of == PAUSE_TICKS),
            Some(Phase::Over { end, .. }) => assert!(wave == 3 && end == End::Victory),
            other => panic!("after wave {wave}: {other:?}"),
        }
    }
    a.ticks(560);
    assert!(phase(&mut a, village).is_some(), "its end is shown");
    a.ticks(50);
    assert_eq!(phase(&mut a, village), None, "it is over");
    let packets = a.packets();
    let hero = effect("village_hero");
    assert_eq!(sent(&packets, hero), recorded(hero));
    // The whole bar once a second, and nothing that takes it away.
    let bar: Vec<_> = packets
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::BossEventPacket(packet) => Some(packet),
            _ => None,
        })
        .collect();
    assert!(bar.iter().all(|bar| bar.event_type == BarEvent::Add));
    assert!((31..=45).contains(&bar.len()), "{} bars", bar.len());
    assert_eq!(&*bar[0].name, "%raid.name");
    assert_eq!(&*bar.last().unwrap().name, "%raid.name - %raid.victory");
    assert!(bar.iter().any(|bar| bar.health_percent == 1.0));
}

/// Who was sent the bar at each of 57 places BDS 1.26.51 put a player at
/// (`raid_watchers.json`, two sessions). Its village had its middle 11 blocks west of
/// the bell the places count from.
#[test]
fn the_bar_reaches_as_far_as_on_bds() {
    use serde_json::Value;
    let recording: Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/raid_watchers.json"
    ))
    .unwrap();
    let (mut a, village, _) = village(86, GameMode::Creative);
    assert!(begin(a.world(), BED));
    let villages = a.world().resource::<Villages>();
    let middle = villages.get(village).unwrap().bounds().centre();
    let mut ours = std::collections::BTreeMap::new();
    for session in recording["cases"]["raid: watchers"]["only"]
        .as_array()
        .unwrap()
    {
        let row = session.as_array().unwrap().iter();
        let mut row = row.filter(|row| row[1] == "bars sent to the walker at");
        let places = row.next().unwrap()[2].as_object().unwrap();
        assert_eq!(places.len(), 57);
        for (place, bars) in places {
            let reached = *ours.entry(place.clone()).or_insert_with(|| {
                let axes: Vec<i32> = place.split(' ').map(|axis| axis.parse().unwrap()).collect();
                let block = middle + IVec3::new(axes[0] + 11, axes[1], axes[2]);
                a.move_player(block.as_dvec3() + DVec3::new(0.5, 0.0, 0.5));
                // No wave comes meanwhile.
                let mut raids = a.world().resource_mut::<Raids>();
                let raid = raids.on_mut(village).unwrap();
                raid.phase = Phase::Gathering { left: 300, of: 300 };
                a.packets();
                a.ticks(20);
                let bars = a.packets().into_iter();
                bars.filter(|packet| matches!(packet, McpePacketData::BossEventPacket(_)))
                    .count()
            });
            assert_eq!(reached, usize::from(bars.as_u64().unwrap() > 0), "{place}");
        }
    }
}

/// Of five players BDS 1.26.51 made the two heroes who had killed a raider, one of
/// them with a single kill from 100 blocks away; who hit one or stood by got nothing
/// (`raid_heroes.json`, two sessions).
#[test]
fn who_killed_a_raider_is_a_hero() {
    use serde_json::Value;
    let recording: Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/raid_heroes.json"
    ))
    .unwrap();
    let (mut a, village, _) = village(87, GameMode::Survival);
    let killer = tough_player(&mut a);
    a.world()
        .entity_mut(killer)
        .insert(PlayerUuid(Uuid::from_u128(1)));
    a.world().insert_resource(Difficulty::Easy);
    let mut player = |number: u128, away: f64| {
        a.world()
            .spawn((
                Player,
                PlayerUuid(Uuid::from_u128(number)),
                Position(GROUND + DVec3::new(away, PLAYER_EYE_HEIGHT, 0.0)),
                Rotation::default(),
                GameMode::Survival,
                Health::new(10_000.0),
                RuntimeEntityId(number as i64),
            ))
            .id()
    };
    let (far, hitter, beside) = (player(1002, 100.0), player(1003, 3.0), player(1004, 5.0));
    assert!(begin(a.world(), BED));
    for wave in 0..3 {
        let raiders = next_wave(&mut a, village);
        for (index, &raider) in raiders.iter().enumerate() {
            let cause = ActorDamageCause::EntityAttack;
            hurt_mob(a.world(), raider, hit(1.0, cause, Some(hitter)));
            let by = if (wave, index) == (0, 0) { far } else { killer };
            hurt_mob(a.world(), raider, hit(10_000.0, cause, Some(by)));
        }
        a.ticks(u64::from(QUIET_TICKS) + 1);
    }
    let hero = effect("village_hero");
    let mut is_hero = |player: Entity| {
        let effects = a.world().get::<Effects>(player);
        effects.is_some_and(|effects| effects.has(hero))
    };
    for session in recording["cases"]["watchers"]["only"].as_array().unwrap() {
        for (name, player) in [
            ("effects", killer),
            ("effects of FarOne", far),
            ("effects of Hitter", hitter),
            ("effects of Beside", beside),
        ] {
            let mut rows = session.as_array().unwrap().iter();
            let theirs = rows.any(|row| {
                let mut effects = row[2].as_array().into_iter().flatten();
                row[1] == name && effects.any(|effect| effect == "village_hero 0")
            });
            assert_eq!(is_hero(player), theirs, "{name}");
        }
    }
}

/// Unload `mob` with its chunk, whose blocks are there again at once; its record.
fn unload(a: &mut Arena, mob: Entity) -> Vec<u8> {
    let record = encode_for_tests(a.world(), mob);
    let feet = a.feet(mob).floor().as_ivec3();
    let (x, z) = world_to_chunk_coords(feet.x, feet.z);
    let world = a.world();
    let chunk = world
        .resource::<ChunkManager>()
        .get_by_coords(x, z)
        .unwrap();
    // An unload takes out the blocks and then the mobs.
    let blocks = world.entity_mut(chunk).take::<ChunkData>().unwrap();
    world.despawn(mob);
    world.entity_mut(chunk).insert(blocks);
    record
}

/// When the chunks of the villagers unload before the middle of the village the
/// raid stands still, however long, and goes on when they are back. It is lost
/// only when the last villager dies.
#[test]
fn a_raid_waits_for_villagers_that_unload() {
    let (mut a, village, resident) = village(81, GameMode::Creative);
    assert!(begin(a.world(), BED));
    a.ticks(5);
    let world = a.world();
    world.get_mut::<Position>(resident).unwrap().0 = GROUND + DVec3::X * 20.0;
    let middle = world.resource::<Villages>().get(village).unwrap();
    let middle = middle.bounds().centre();
    assert_eq!(world_to_chunk_coords(middle.x, middle.z), (0, 0));
    let record = unload(&mut a, resident);
    // Longer than a village may take to be one again.
    a.ticks(1_300);
    assert!(record::save(a.world()).is_some(), "it waits");
    assert_eq!(phase(&mut a, village), None, "for a village");

    let back = restore_mob(a.world(), &record).unwrap();
    a.world().get_mut::<Position>(back).unwrap().0 = GROUND;
    look(&mut a, back);
    let village = a.world().get::<Member>(back).unwrap().village;
    a.ticks(3);
    assert!(matches!(
        phase(&mut a, village),
        Some(Phase::Gathering { .. })
    ));
    kill_mob(a.world(), back);
    a.ticks(25);
    assert!(record::save(a.world()).is_none(), "it is lost");
}

/// A raider that is unloaded with its chunk still counts for its raid and is in
/// it again when it is back. One that comes back to no raid may despawn.
#[test]
fn a_raider_that_unloads_stays_in_its_raid() {
    let (mut a, village, _) = village(75, GameMode::Creative);
    assert!(begin(a.world(), BED));
    let raiders = next_wave(&mut a, village);
    for &raider in &raiders {
        without::<NearestAttackableTargetGoal>(&mut a, raider);
    }
    let (&last, others) = raiders.split_last().unwrap();
    for &other in others {
        a.world().despawn(other);
    }
    let record = unload(&mut a, last);
    a.ticks(3);
    assert_eq!(phase(&mut a, village), Some(Phase::Fighting), "not beaten");
    let back = restore_mob(a.world(), &record).unwrap();
    a.ticks(2);
    let raids = a.world().resource::<Raids>();
    assert_eq!(raids.on(village).unwrap().raiders(), [back]);
    assert!(a.world().get::<Raider>(back).is_some());
    assert!(a.world().get::<Persistent>(back).is_some());

    a.world().despawn(back);
    a.world().insert_resource(Raids::default());
    let forgotten = restore_mob(a.world(), &record).unwrap();
    // Beside a player it does not despawn once it may.
    let there = a.feet(forgotten);
    a.move_player(there + DVec3::X * 3.0);
    a.ticks(2);
    assert!(a.world().get::<Raider>(forgotten).is_none());
    assert!(a.world().get::<Persistent>(forgotten).is_none());
}

/// A raid ends in defeat with the last villager: the raiders cheer for 30
/// seconds (`behavior.celebrate`) and may despawn after that. One that takes two
/// days just ends.
#[test]
fn a_raid_ends_with_the_village_or_with_its_time() {
    for defeat in [true, false] {
        let (mut a, village, resident) = village(73, GameMode::Creative);
        assert!(begin(a.world(), BED));
        let raiders = next_wave(&mut a, village);
        for &raider in &raiders {
            without::<NearestAttackableTargetGoal>(&mut a, raider);
        }
        // Near a player they do not despawn once they may, and it sees the bar.
        let there = a.feet(raiders[0]);
        a.move_player(GROUND + (there - GROUND) * 0.7);
        if defeat {
            a.world().despawn(resident);
        } else {
            a.world().resource_mut::<TickCounter>().current += 50_000;
        }
        a.ticks(3);
        let expected = if defeat { End::Defeat } else { End::Expired };
        let over = phase(&mut a, village);
        assert!(matches!(over, Some(Phase::Over { end, .. }) if end == expected));
        if defeat {
            // As on BDS the bar of a lost raid stays where it stood: here nobody
            // was hurt.
            a.packets();
            a.ticks(25);
            let shares: Vec<f32> = a
                .packets()
                .iter()
                .filter_map(|packet| match packet {
                    McpePacketData::BossEventPacket(bar) => Some(bar.health_percent),
                    _ => None,
                })
                .collect();
            assert!(!shares.is_empty() && shares.iter().all(|share| *share == 1.0));
        }
        for &raider in &raiders {
            let mob = a.world().entity(raider);
            assert!(!mob.contains::<Raider>() && !mob.contains::<Persistent>());
            assert_eq!(mob.contains::<CelebrateGoal>(), defeat);
        }
        if !defeat {
            continue;
        }
        let first = raiders[0];
        let mut highest = 0.0f64;
        for _ in 0..400 {
            a.ticks(1);
            highest = highest.max(a.feet(first).y - SURFACE);
        }
        assert!(highest > 0.5, "it jumps, {highest} high");
        wait(&mut a, 300, "the party ends", |a| {
            a.world().get::<CelebrateGoal>(first).is_none()
        });
    }
}

/// As a raid begins the village's bell rings and who hears it hides
/// (`behavior.hide`): the villager goes to its bed and stays there while raiders
/// are about. After the victory it lets fireworks off for 30 seconds
/// (`behavior.celebrate_survive`).
#[test]
fn villagers_hide_from_a_raid_and_celebrate_its_end() {
    let (mut a, village, resident) = village(76, GameMode::Creative);
    let bell = IVec3::new(-3, 64, 2);
    put(&mut a, bell, "minecraft:bell");
    look(&mut a, resident);
    let feet = GROUND - DVec3::Z * 12.0;
    a.world().get_mut::<Position>(resident).unwrap().0 = feet;
    a.world().entity_mut(resident).insert(Health::new(10_000.0));
    a.world().insert_resource(Difficulty::Easy);
    assert!(a.world().get::<Alarmed>(resident).is_none());
    assert!(begin(a.world(), BED));
    a.ticks(1);
    let raids = a.world().resource::<Raids>();
    assert_eq!(raids.on(village).unwrap().waves, 3);
    let alarmed = a.world().get::<Alarmed>(resident).copied();
    let now = a.world().resource::<TickCounter>().current;
    let until = alarmed.expect("it heard the bell").until;
    assert!((now + 599..=now + 600).contains(&until), "{until}, {now}");
    wait(&mut a, 500, "it is at its bed", |a| {
        a.feet(resident).distance(BED.as_dvec3()) < 3.0
    });
    for _ in 0..3 {
        let raiders = next_wave(&mut a, village);
        a.world().entity_mut(resident).remove::<Alarmed>();
        a.ticks(21);
        let hides = a.world().get::<Alarmed>(resident).is_some();
        assert!(hides, "raiders are about");
        for raider in raiders {
            kill_mob(a.world(), raider);
        }
        a.ticks(u64::from(QUIET_TICKS) + 1);
    }
    assert!(a.world().get::<Alarmed>(resident).is_none());
    a.ticks(2);
    assert!(a.world().get::<CheerSurvivalGoal>(resident).is_some());
    let mut rockets = 0;
    wait(&mut a, 700, "the party ends", |a| {
        let world = a.world();
        rockets = rockets.max(world.query::<&Rocket>().iter(world).count());
        world.get::<CheerSurvivalGoal>(resident).is_none()
    });
    assert!(rockets > 0, "no fireworks");
}

/// `can_join_raid`: an illager in a village under attack is of the raid once a
/// raider was near it for 100 ticks, and so are those near that one; not one that
/// nobody comes near, nor one outside, nor a cow.
#[test]
fn illagers_near_a_raid_join_it() {
    let (mut a, village, _) = village(77, GameMode::Creative);
    let kinds = [
        "vindicator",
        "pillager",
        "evocation_illager",
        "witch",
        "ravager",
    ];
    let all: Vec<Entity> = (0..5)
        .zip(kinds)
        .map(|(index, kind)| {
            let place = GROUND + DVec3::new(10.0, 0.0, 4.0 * f64::from(index));
            still(&mut a, &format!("minecraft:{kind}"), place)
        })
        .collect();
    let far = still(&mut a, "minecraft:vindicator", GROUND + DVec3::X * 50.0);
    let cow = still(&mut a, "minecraft:cow", GROUND + DVec3::X * 12.0);
    assert!(begin(a.world(), BED));
    let wave = next_wave(&mut a, village);
    for &raider in &wave {
        without::<MobBrain>(&mut a, raider);
    }
    a.ticks(300);
    for (mob, kind) in all.iter().zip(kinds) {
        assert!(
            a.world().get::<Raider>(*mob).is_none(),
            "{kind}: nobody near"
        );
    }
    let place = GROUND + DVec3::X * 20.0;
    a.world().get_mut::<Position>(wave[0]).unwrap().0 = place;
    a.ticks(90);
    assert!(a.world().get::<Raider>(all[0]).is_none(), "not at once");
    a.ticks(300);
    let raids = a.world().resource::<Raids>();
    let raiders = raids.on(village).unwrap().raiders().to_vec();
    assert_eq!(raiders.len(), wave.len() + kinds.len());
    for (mob, kind) in all.iter().zip(kinds) {
        assert!(raiders.contains(mob), "{kind}");
        assert!(a.world().get::<Persistent>(*mob).is_some(), "{kind}");
    }
    for mob in [far, cow] {
        assert!(!raiders.contains(&mob) && a.world().get::<Raider>(mob).is_none());
    }
}

/// Our raid with everybody where BDS 1.26.51 had them (`raid_join.json`, two
/// sessions): four that cannot move stand 14 blocks from the bell from the first
/// wave on. Those of the first three waves do not bring them in, the fourth does,
/// and then the next pause waits for their death.
#[test]
fn guests_join_a_raid_when_bds_counts_them() {
    use serde_json::Value;
    let recording: Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/technical/raid_join.json"
    ))
    .unwrap();
    let case = &recording["cases"]["join"];
    // The recording counts from the bell.
    let place = |raider: &Value| {
        let axis = |index: usize| raider[index].as_f64().unwrap();
        DVec3::new(axis(1), SURFACE + axis(2), axis(3))
    };
    for session in 0..2 {
        let rows = || {
            let own = case["only"][session].as_array().unwrap();
            case["rows"].as_array().unwrap().iter().chain(own)
        };
        let tick = |row: &Value| row[0].as_u64().unwrap();
        let mut waves: Vec<u64> = rows().filter(|row| row[1] == "wave").map(tick).collect();
        waves.sort_unstable();
        let (mut a, village, _) = village(84, GameMode::Creative);
        assert!(begin(a.world(), BED));
        let guests = [
            ("minecraft:vindicator", -6.0),
            ("minecraft:pillager", -3.0),
            ("minecraft:ravager", 0.0),
            ("minecraft:witch", 3.0),
        ]
        .map(|(kind, z)| still(&mut a, kind, DVec3::new(14.5, SURFACE, z)));
        let is_guest = |at: &DVec3| (at.x - 14.6).abs() < 0.4 && at.z.abs() < 6.5;
        for (wave, &start) in waves.iter().enumerate().take(4) {
            let raiders = next_wave(&mut a, village);
            for &raider in &raiders {
                without::<MobBrain>(&mut a, raider);
            }
            // Where BDS had them as they came and at each look.
            let came = rows().filter(|row| row[1] == "raider" && row[0] == start);
            let mut looks = vec![(start, came.map(|row| place(&row[2])).collect::<Vec<_>>())];
            looks[0].1.truncate(raiders.len());
            for row in rows().filter(|row| row[1] == "raiders at") {
                if tick(row) > start && tick(row) < start + 200 {
                    let all = row[2].as_array().unwrap().iter().map(place);
                    let own = all.filter(|at| !is_guest(at) && at.x < 70.0);
                    looks.push((tick(row), own.collect()));
                }
            }
            looks.sort_by_key(|look| look.0);
            // The last of a wave fell 201 ticks after it came.
            looks.push((start + 201, Vec::new()));
            let mut now = start;
            for (at, places) in looks {
                a.ticks(at - now);
                now = at;
                for (index, &raider) in raiders.iter().enumerate() {
                    if a.world().get::<Raider>(raider).is_none() {
                        continue;
                    }
                    match places.get(index) {
                        Some(&at) => a.world().get_mut::<Position>(raider).unwrap().0 = at,
                        None => {
                            kill_mob(a.world(), raider);
                        }
                    }
                }
            }
            a.ticks(u64::from(QUIET_TICKS) + 30);
            for &guest in &guests {
                let joined = a.world().get::<Raider>(guest).is_some();
                assert_eq!(joined, wave == 3, "session {session}, wave {}", wave + 1);
            }
        }
        a.ticks(300);
        assert_eq!(phase(&mut a, village), Some(Phase::Fighting));
        for guest in guests {
            kill_mob(a.world(), guest);
        }
        wait(&mut a, QUIET_TICKS + 5, "the pause", |a| {
            matches!(phase(a, village), Some(Phase::Gathering { .. }))
        });
    }
}

/// A raid counts at most as many as its record holds: riders beyond that ride on
/// without it, and the raid is read again.
#[test]
fn a_raid_with_many_riders_can_be_read_again() {
    let (mut a, village, _) = village(85, GameMode::Creative);
    assert!(begin(a.world(), BED));
    let wave = next_wave(&mut a, village);
    for _ in 0..40 {
        let rider = still(&mut a, "minecraft:chicken", GROUND);
        a.world().entity_mut(rider).insert(Riding(wave[0]));
    }
    tick_raids(a.world());
    let raids = a.world().resource::<Raids>();
    assert_eq!(raids.on(village).unwrap().raiders().len(), 32);
    let record = record::save(a.world()).expect("a raid");
    let now = a.world().resource::<TickCounter>().current;
    assert!(record::load(&record, now).is_some());
}

/// `raid.horn` sounds with a wave and every 600 ticks while one of it lives. With
/// no player near nothing goes on, and the raid is where it was when one is back.
#[test]
fn the_horn_sounds_again_and_a_raid_without_players_waits() {
    let (mut a, village, _) = village(83, GameMode::Creative);
    let horns = |a: &mut Arena| {
        a.packets()
            .iter()
            .filter(|packet| {
                matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                    if sound.sound_event == "raid.horn")
            })
            .count()
    };
    assert!(begin(a.world(), BED));
    a.ticks(50);
    a.move_player(GROUND + DVec3::X * 600.0);
    a.ticks(21);
    let before = phase(&mut a, village);
    a.ticks(200);
    assert_eq!(phase(&mut a, village), before, "nobody is near");
    a.move_player(GROUND);
    a.ticks(30);
    assert_ne!(phase(&mut a, village), before);

    let wave = next_wave(&mut a, village);
    for &raider in &wave {
        without::<MobBrain>(&mut a, raider);
    }
    // They stand 52 blocks off or more: the player goes where the horn is heard.
    let place = GROUND + DVec3::X * 30.0;
    for &raider in &wave {
        a.world().get_mut::<Position>(raider).unwrap().0 = place;
    }
    horns(&mut a);
    a.ticks(1_250);
    assert_eq!(horns(&mut a), 2);
}

/// A saved raid waits until its village is there again and goes on with its
/// raiders and where it was, until its time is over.
#[test]
fn a_saved_raid_goes_on() {
    let (mut a, village, _) = village(78, GameMode::Creative);
    assert!(record::save(a.world()).is_none(), "nothing to save");
    assert!(begin(a.world(), BED));
    let raiders = next_wave(&mut a, village);
    for &raider in &raiders {
        without::<NearestAttackableTargetGoal>(&mut a, raider);
    }
    let raid = record::save(a.world()).expect("a raid");
    let mobs: Vec<Vec<u8>> = raiders
        .iter()
        .map(|&raider| encode_for_tests(a.world(), raider))
        .collect();
    for &raider in &raiders {
        a.world().despawn(raider);
    }
    let now = a.world().resource::<TickCounter>().current;
    a.world()
        .insert_resource(record::load(&raid, now).expect("readable"));
    a.ticks(3);
    assert_eq!(phase(&mut a, village), Some(Phase::Fighting));
    let raids = a.world().resource::<Raids>();
    let restored = raids.on(village).unwrap();
    assert_eq!((restored.wave, restored.waves), (1, 5));
    assert!(restored.raiders().is_empty());
    for mob in &mobs {
        let raider = restore_mob(a.world(), mob).unwrap();
        assert!(a.world().get::<Raider>(raider).is_some());
    }
    a.ticks(2);
    let raids = a.world().resource::<Raids>();
    assert_eq!(raids.on(village).unwrap().raiders().len(), raiders.len());

    // Its village does not come back.
    a.world()
        .insert_resource(record::load(&raid, now).expect("readable"));
    let residents = a.world().resource::<Villages>().get(village).unwrap();
    for resident in residents.villagers().to_vec() {
        a.world().despawn(resident);
    }
    a.ticks(5);
    assert!(record::save(a.world()).is_some(), "it waits");
    a.world().resource_mut::<TickCounter>().current += 50_000;
    a.ticks(2);
    assert!(record::save(a.world()).is_none(), "but not for ever");
}

/// The raid groups' `loot`: a raider of a raid may drop several emeralds. Of the
/// others a pillager drops none, and a vindicator one at most, from its own
/// table.
#[test]
fn raiders_of_a_raid_drop_emeralds() {
    let event = "minecraft:spawn_for_raid";
    for (kind, own) in [("minecraft:pillager", 0), ("minecraft:vindicator", 1)] {
        for raid in [true, false] {
            let mut a = field(79, GameMode::Survival, 1, |_| None);
            let (mut emeralds, mut most) = (0, 0);
            for _ in 0..40 {
                let mob = if raid {
                    let mob = summon(&mut a, kind, event, GROUND, 0.0);
                    without::<MobBrain>(&mut a, mob);
                    mob
                } else {
                    still(&mut a, kind, GROUND)
                };
                a.kill_by_player(mob);
                a.ticks(1);
                let drops = a.take_drops().into_iter();
                let dropped = drops
                    .filter(|(item, _)| item == "minecraft:emerald")
                    .map(|(_, count)| count)
                    .sum::<u32>();
                emeralds += dropped;
                most = most.max(dropped);
            }
            if raid {
                assert!((10..400).contains(&emeralds), "{kind}: {emeralds}");
                assert!(most > own, "{kind}: {most} from one");
            } else {
                assert_eq!(most, own, "{kind} without a raid");
            }
        }
    }
}

/// The witch's `shooter`: beside a hurt raider of its raid it throws healing.
#[test]
fn a_witch_heals_raiders() {
    let (mut a, village, _) = village(80, GameMode::Creative);
    assert!(begin(a.world(), BED));
    let raiders = next_wave(&mut a, village);
    let hurt = raiders[0];
    for &other in &raiders[1..] {
        a.world().despawn(other);
    }
    without::<MobBrain>(&mut a, hurt);
    a.world().get_mut::<Health>(hurt).unwrap().current = 2.0;
    let place = a.feet(hurt) + DVec3::X * 5.0;
    let raid = *a.world().get::<Raider>(hurt).unwrap();
    let event = "minecraft:spawn_for_raid";
    let witch = summon(&mut a, "minecraft:witch", event, place, 0.0);
    a.world().entity_mut(witch).insert(raid);
    wait(&mut a, 600, "it is healed", |a| {
        a.world().get::<Health>(hurt).unwrap().current > 2.0
    });
}

/// `behavior.move_to_village`: a raider goes to the places of the village.
#[test]
fn raiders_go_through_the_village() {
    for kind in ["vindicator", "evocation_illager", "witch", "ravager"] {
        let (mut a, _, _) = village(74, GameMode::Creative);
        // An evoker keeps 8 blocks from any player.
        a.move_player(GROUND - DVec3::X * 20.0);
        let feet = GROUND + DVec3::X * 34.0;
        let event = "minecraft:spawn_for_raid";
        let identifier = format!("minecraft:{kind}");
        let raider = summon(&mut a, &identifier, event, feet, 0.0);
        without::<NearestAttackableTargetGoal>(&mut a, raider);
        wait(&mut a, 1_500, kind, |a| {
            a.feet(raider).distance(BED.as_dvec3()) < 5.0
        });
    }
}

/// How far beyond the side of bounds of `half` the place `at` lies, both from the middle.
fn beyond([x, z]: [f64; 2], half: [f64; 2]) -> f64 {
    let far = x.hypot(z);
    far - (half[0] * far / x.abs()).min(half[1] * far / z.abs())
}

/// Where waves stand: ours against those of eight raids in villages whose bells
/// stood 4 to 30 blocks from the first bed, the middle of the bounds. BDS saves the
/// very place of its last wave; of the others the middle of the raiders is known,
/// a block or two off.
#[test]
fn waves_stand_where_they_do_on_bds() {
    let recording: serde_json::Value =
        serde_json::from_str(include_str!("../raid/testdata/bds-1.26.71-waves.json")).unwrap();
    let half: [f64; 2] = serde_json::from_value(recording["half of the bounds"].clone()).unwrap();
    let pair =
        |value: &serde_json::Value| -> [f64; 2] { serde_json::from_value(value.clone()).unwrap() };
    let saved = recording["saved"].as_array().unwrap();
    assert!(saved.len() >= 4);
    for raid in saved {
        assert_eq!(pair(&raid["half"]), half);
        assert!(
            raid::WAVE_BEYOND.contains(&beyond(pair(&raid["spawn"]), half)),
            "{raid}"
        );
    }
    let waves = recording["waves"].as_array().unwrap();
    let mut bds: Vec<f64> = Vec::new();
    for wave in waves {
        let at = pair(&wave["at"]);
        bds.push(beyond(at, half));
        for raider in wave["raiders"].as_array().unwrap() {
            let spread = f64::from(2 * raid::WAVE_SPREAD) / 2.0 + 0.5;
            for (axis, middle) in at.into_iter().enumerate() {
                let aside = raider[axis + 1].as_f64().unwrap() - middle;
                assert!(aside.abs() <= spread, "{raider}");
            }
        }
    }
    assert!(bds.len() >= 20);
    let side = f64::from(raid::WAVE_SPREAD) / 2.0;
    assert!(bds.iter().all(|far| {
        (raid::WAVE_BEYOND.start - side..=raid::WAVE_BEYOND.end + side).contains(far)
    }));

    let mut a = arena_of(97, Difficulty::Normal, GameMode::Creative, 5, |_| None);
    let bounds = Bounds {
        min: IVec3::new(-32, 52, -32),
        max: IVec3::new(32, 76, 32),
    };
    let mut ours: Vec<f64> = Vec::new();
    for _ in 0..1000 {
        let feet = raid::wave_place(a.world(), bounds).unwrap();
        ours.push(beyond([feet.x - 0.5, feet.z - 0.5], half));
    }
    // The largest gap between the two distributions (Kolmogorov and Smirnov): beyond
    // 1.95 / sqrt(n) once in a thousand times for one rule. The old ring, 52 to 72
    // blocks from the middle, is 0.6 off.
    let share = |all: &[f64], far: f64| {
        all.iter().filter(|other| **other <= far).count() as f64 / all.len() as f64
    };
    let gap = bds
        .iter()
        .map(|&far| (share(&ours, far) - share(&bds, far)).abs())
        .fold(0.0, f64::max);
    let count = (bds.len() * ours.len()) as f64 / (bds.len() + ours.len()) as f64;
    assert!(gap < 1.95 / count.sqrt(), "{gap} for {} waves", bds.len());
}
