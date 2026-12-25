//! Raids: the omens that start one, its waves, what players see of it, how it
//! ends, and what raiders do when nobody is there to fight. How each raider
//! fights is in [`raiders`](super::raiders), [`illagers`](super::illagers),
//! [`evoker`](super::evoker) and [`witch`](super::witch).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacketData;
use jolyne::valentine::types::EnumsBossEventUpdateType as BarEvent;
use unastar_data::actor_components::body::ActorDamageCause;
use uuid::Uuid;

use super::drowned::summon;
use super::facets::{Arena, SURFACE};
use super::pets::wait;
use super::rabbit::field;
use super::raiders::{GROUND, hit, tough_player, without};
use super::villager::{UNSKILLED, look, put_bed, villager};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{ActiveEffect, EffectType, Effects, GameMode, PlayerUuid};
use crate::entity::effects;
use crate::entity::mob::combat::hurt_mob;
use crate::entity::mob::components::NearestAttackableTargetGoal;
use crate::entity::mob::components::raider::{CelebrateGoal, MoveToVillageGoal};
use crate::entity::mob::raid::omen::RAID_OMEN_TICKS;
use crate::entity::mob::raid::{End, PAUSE_TICKS, Phase, Raider, Raids, begin};
use crate::entity::mob::state::Persistent;
use crate::entity::mob::village::settlement::{Member, VillageId};
use crate::entity::mob::*;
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
        a.ticks(3);
        let looms = feet == GROUND;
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
    for (wave, pillagers, vindicators) in [(1, 4, 0), (2, 3, 2), (3, 3, 0)] {
        let raiders = next_wave(&mut a, village);
        let mut came = [0, 0];
        for &raider in &raiders {
            let mob = a.world().entity(raider);
            assert!(mob.contains::<Raider>() && mob.contains::<MoveToVillageGoal>());
            assert!(mob.contains::<Persistent>());
            let kind = &*mob.get::<MobKind>().unwrap().0.identifier;
            came[0] += u32::from(kind == "minecraft:pillager");
            came[1] += u32::from(kind == "minecraft:vindicator");
            let way = a.feet(raider) - BED.as_dvec3();
            assert!(way.x.abs() < 70.0 && way.z.abs() < 70.0, "{way}");
        }
        assert_eq!(came, [pillagers, vindicators], "wave {wave}");
        for raider in raiders {
            let blow = hit(10_000.0, ActorDamageCause::EntityAttack, Some(player));
            hurt_mob(a.world(), raider, blow);
        }
        a.ticks(2);
        assert_eq!(has(&mut a, "village_hero"), wave == 3, "after wave {wave}");
        match phase(&mut a, village) {
            Some(Phase::Gathering { of, .. }) => assert!(wave < 3 && of == PAUSE_TICKS),
            Some(Phase::Over { end, .. }) => assert!(wave == 3 && end == End::Victory),
            other => panic!("after wave {wave}: {other:?}"),
        }
    }
    a.ticks(250);
    assert_eq!(phase(&mut a, village), None, "it is over");
    let bar: Vec<BarEvent> = a
        .packets()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::BossEventPacket(packet) => Some(packet.event_type),
            _ => None,
        })
        .collect();
    let count = |event: BarEvent| bar.iter().filter(|sent| **sent == event).count();
    assert_eq!(bar.first(), Some(&BarEvent::Add));
    assert_eq!(bar.last(), Some(&BarEvent::Remove));
    assert_eq!((count(BarEvent::Add), count(BarEvent::Remove)), (1, 1));
    assert!(count(BarEvent::UpdatePercent) > 3);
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
        // Beside a player they do not despawn once they may.
        let there = a.feet(raiders[0]);
        a.move_player(there + DVec3::X * 3.0);
        if defeat {
            a.world().despawn(resident);
        } else {
            a.world().resource_mut::<TickCounter>().current += 50_000;
        }
        a.ticks(3);
        let expected = if defeat { End::Defeat } else { End::Expired };
        let over = phase(&mut a, village);
        assert!(matches!(over, Some(Phase::Over { end, .. }) if end == expected));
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

/// `behavior.move_to_village`: a raider goes to the places of the village.
#[test]
fn raiders_go_through_the_village() {
    let (mut a, _, _) = village(74, GameMode::Creative);
    let feet = GROUND + DVec3::X * 34.0;
    let event = "minecraft:spawn_for_raid";
    let raider = summon(&mut a, "minecraft:vindicator", event, feet, 0.0);
    without::<NearestAttackableTargetGoal>(&mut a, raider);
    wait(&mut a, 1_500, "it reaches the bed", |a| {
        a.feet(raider).distance(BED.as_dvec3()) < 5.0
    });
}
