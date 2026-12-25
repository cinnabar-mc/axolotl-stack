//! The evoker: its fangs near and far, their bite, its vexes and the sheep
//! it recolours. Timings and counts are the vanilla definition's.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::types::DataItemEntryPayload;
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};

use super::facets::{Arena, SURFACE, arena, block, floor};
use super::hostile::native;
use super::raiders::{EVOKER, GROUND, VINDICATOR, data, health, still, tough_player, without};
use crate::entity::components::{GameMode, Position, Rotation, RuntimeId};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::evocation_fang::{EvocationFang, FANG_BITE_TICK, add_actor_packet, spawn_fang};
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::spell::SummonedBy;
use crate::entity::mob::components::color::{ActorColor, color_of, set_color};
use crate::entity::mob::components::{
    AvoidMobTypeGoal, DamageOverTime, RandomStrollGoal, SummonEntityGoal, Timer,
};
use crate::entity::{evocation_fang, guardian_ghost};
use crate::world::rules::{Difficulty, GameRules};

const VEX: &str = "minecraft:vex";
/// Ticks a fang stays (1.1 s).
const FANG_LIFE: u64 = 22;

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

/// `behavior.summon_entity`: at a target within 3 blocks, five fangs 1.5
/// blocks around the evoker a second into the cast and eight more 2.5 blocks
/// around it three ticks later.
#[test]
fn a_near_target_gets_two_rings_of_fangs() {
    let (mut a, mob) = duel(360, 2.0, |index| index < 2);
    let centre = a.feet(mob);
    let risen = cast(&mut a, mob, 40);
    let ring = |tick: u64, radius: f64| {
        let ring: Vec<DVec3> = risen
            .iter()
            .filter(|(since, _)| *since == tick)
            .map(|(_, at)| *at)
            .collect();
        for at in &ring {
            assert!(((*at - centre).length() - radius).abs() < 1e-6, "{at}");
        }
        ring.len()
    };
    assert_eq!((ring(20, 1.5), ring(23, 2.5)), (5, 8), "{risen:?}");
    assert_eq!(risen.len(), 13);
}

/// Farther targets get a line of sixteen fangs, one a tick, 1.25 blocks
/// apart toward them; the evoker holds its pose for two seconds, shows its
/// colour, and casts again five seconds after it began.
#[test]
fn a_far_target_gets_a_line_of_fangs() {
    let (mut a, mob) = duel(361, 8.0, |index| index < 2);
    let from = a.feet(mob);
    let risen = cast(&mut a, mob, 40);
    assert_eq!(risen.len(), 16, "{risen:?}");
    for (index, (since, at)) in risen.iter().enumerate() {
        assert_eq!(*since, 20 + index as u64);
        let along = 1.25 * (index + 1) as f64;
        assert!((*at - (from - DVec3::X * along)).length() < 1e-6, "{at}");
    }
    assert!(!casting(&mut a, mob), "two seconds of casting");
    let again = (41..=120u64).find(|_| {
        a.ticks(1);
        casting(&mut a, mob)
    });
    assert_eq!(again, Some(100));
    let colour = data(&mut a, mob, ids::DATA_SPELL_CASTING_COLOR);
    assert_eq!(colour, Some(i64::from(0xFF66_4D59_u32 as i32)));
}

/// Fangs rise on the ground they find: down a one-block step and up on a
/// slab, and nowhere over a pit.
#[test]
fn fangs_follow_the_ground() {
    let (air, slab) = (block("minecraft:air"), block("minecraft:smooth_stone_slab"));
    let mut a = arena(
        362,
        Difficulty::Normal,
        GameMode::Survival,
        move |pos| match (pos.x, pos.y) {
            (4..=5, 60..=63) => Some(air),
            (2, 64) => Some(slab),
            _ => None,
        },
    );
    tough_player(&mut a);
    a.move_player(GROUND);
    let mob = a.adult(EVOKER, GROUND + DVec3::X * 8.0);
    without::<AvoidMobTypeGoal>(&mut a, mob);
    without::<RandomStrollGoal>(&mut a, mob);
    let line = (0..200).any(|_| {
        a.ticks(1);
        fangs(&mut a).len() >= 10
    });
    assert!(line);
    for (_, at, _) in fangs(&mut a) {
        assert!(!(4.0..6.0).contains(&at.x), "a fang over the pit at {at}");
        let ground = if (2.0..3.0).contains(&at.x) { 0.5 } else { 0.0 };
        assert_eq!(at.y, SURFACE + ground, "{at}");
    }
}

/// The fang: 6 magic damage once, 8 ticks after it rose, to a player and a
/// cow in its jaws, none to its evoker, a vindicator or its evoker's vex;
/// gone after 22 ticks, and its viewers are told both.
#[test]
fn a_fang_bites_once_and_leaves() {
    let mut a = floor(363, Difficulty::Normal, GameMode::Survival);
    let player = tough_player(&mut a);
    a.move_player(GROUND);
    let evoker = still(&mut a, EVOKER, GROUND + DVec3::X * 0.4);
    let vindicator = still(&mut a, VINDICATOR, GROUND + DVec3::Z * 0.4);
    let vex = still(&mut a, VEX, GROUND);
    let cow = still(&mut a, "minecraft:cow", GROUND);
    let world = a.world();
    world.entity_mut(vex).insert(SummonedBy(evoker));
    let everyone = [player, cow, evoker, vindicator, vex];
    let before = everyone.map(|actor| health(&mut a, actor));
    a.packets();
    let fang = spawn_fang(a.world(), Some(evoker), GROUND, 0.0, FANG_LIFE);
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
    assert_eq!(lost, [6.0, 6.0, 0.0, 0.0, 0.0]);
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
    let fang = spawn_fang(a.world(), None, GROUND, 0.0, FANG_LIFE);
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
    fn vexes(a: &mut Arena) -> Vec<Entity> {
        let world = a.world();
        world
            .query::<(Entity, &MobKind)>()
            .iter(world)
            .filter(|(_, kind)| &*kind.0.identifier == VEX)
            .map(|(vex, _)| vex)
            .collect()
    }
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

    let (mut a, mob) = duel(366, 8.0, |index| index == 2);
    for _ in 0..8 {
        let feet = a.feet(mob) + DVec3::Y * 3.0;
        still(&mut a, VEX, feet);
    }
    for _ in 0..200 {
        a.ticks(1);
        assert!(!casting(&mut a, mob), "a ninth vex");
    }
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

/// With `mobGriefing` off an evoker leaves the blue sheep blue, and turning
/// it off stops a spell already begun.
#[test]
fn an_evoker_leaves_sheep_alone_without_mob_griefing() {
    for off_from_the_start in [true, false] {
        let mut a = floor(369, Difficulty::Normal, GameMode::Creative);
        let mob = a.adult(EVOKER, GROUND);
        let sheep = still(&mut a, "minecraft:sheep", GROUND + DVec3::X * 3.0);
        set_color(&mut a.world().entity_mut(sheep), ActorColor(11));
        if !off_from_the_start {
            let began = (0..60).any(|_| {
                a.ticks(1);
                casting(&mut a, mob)
            });
            assert!(began);
        }
        a.world().resource_mut::<GameRules>().mob_griefing = false;
        for _ in 0..200 {
            a.ticks(1);
            assert!(!casting(&mut a, mob), "{off_from_the_start}");
        }
        assert_eq!(color_of(a.world(), sheep), Some(11));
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
