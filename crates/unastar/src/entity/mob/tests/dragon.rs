//! The ender dragon through whole fights on a floor of the test's: its native
//! `AddActor`, its rounds and landings, its breath and fireballs, what hurts and
//! heals it, what it breaks, its death; and the dragon egg. The `AddActor` and the
//! death are compared with BDS 1.26.51's, the rest is checked against the
//! definition's groups and the published numbers of its goals; its perch goes tick by
//! tick as BDS's does. How it steers and where its parts are has tests next to the
//! code.

use std::collections::HashSet;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    BlockPos, DataItemEntryPayload, EnumsActorEvent, EnumsBossEventUpdateType as BarEvent,
    EnumsPlayerActionType,
};
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, arena_of, block};
use super::hostile::{assert_add_actor_matches, native, native_of_1_26_51};
use crate::entity::components::{GameMode, Health, MainInventory, Position, Rotation, Velocity};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::dragon::{
    self, Dragon, FIRST_EXPERIENCE, HealsDragons, LATER_EXPERIENCE, Phase, Stage,
};
use crate::entity::mob::components::dragon::{DragonHoldingPattern, DragonLanding};
use crate::entity::mob::components::{DamageSensorConfig, KnockbackPower, OnDeath};
use crate::entity::mob::state::{Dead, LastHurt};
use crate::entity::mob::*;
use crate::entity::projectile::ProjectileFlight;
use crate::entity::projectile::cloud::{Breath, breathe};
use crate::entity::systems::BlockSource;
use crate::entity::xp_orb::XpOrb;
use crate::server::game::item_use::{ItemUseQueue, UseRequest};
use crate::server::game::packet_queues::{BlockAction, BlockPacketQueue};
use crate::world::rules::{Difficulty, GameRules};

const DRAGON: &str = "minecraft:ender_dragon";
const COW: &str = "minecraft:cow";
const FIREBALL: &str = "minecraft:dragon_fireball";
const CLOUD: &str = "minecraft:area_effect_cloud";
const CENTRE: DVec3 = DVec3::new(0.0, SURFACE, 0.0);
/// In a hundred simulated fights a dragon never took longer than 3600 ticks to
/// come down to its perch.
const LONG: u32 = 9_000;

/// A floor wide enough for a dragon's rounds.
fn island(seed: u64, mode: GameMode) -> Arena {
    island_of(seed, mode, 5)
}

/// A floor over chunks `-chunks..=chunks`, without other spawns; its player
/// outlives the test. Mobs break no blocks unless the test turns `mobGriefing`
/// on.
fn island_of(seed: u64, mode: GameMode, chunks: i32) -> Arena {
    let mut a = arena_of(seed, Difficulty::Normal, mode, chunks, |_| None);
    let player = a.player;
    let world = a.world();
    let mut rules = world.resource_mut::<GameRules>();
    rules.do_mob_spawning = false;
    rules.mob_griefing = false;
    world.entity_mut(player).insert(Health::new(100_000.0));
    a
}

fn phase(a: &mut Arena, dragon: Entity) -> Phase {
    a.world().get::<Dragon>(dragon).unwrap().phase()
}

/// Tick at most [`LONG`] ticks until `wanted`; whether it came.
fn until(a: &mut Arena, mut wanted: impl FnMut(&mut Arena) -> bool) -> bool {
    (0..LONG).any(|_| {
        a.ticks(1);
        wanted(a)
    })
}

/// A dragon that just came down onto its perch.
fn perched(a: &mut Arena) -> Entity {
    let dragon = a.adult(DRAGON, CENTRE + DVec3::Y * 20.0);
    let down = until(a, |a| phase(a, dragon).perched());
    assert!(down, "{:?}", phase(a, dragon));
    dragon
}

fn all(a: &mut Arena, identifier: &str) -> Vec<Entity> {
    let world = a.world();
    world
        .query::<(Entity, &MobKind)>()
        .iter(world)
        .filter(|(_, kind)| kind.0.identifier.as_ref() == identifier)
        .map(|(entity, _)| entity)
        .collect()
}

/// A mob without its AI that outlives the test.
fn tough(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let mob = a.adult(identifier, feet);
    a.world()
        .entity_mut(mob)
        .remove::<ai::MobBrain>()
        .insert(Health::new(10_000.0));
    mob
}

/// The radius the viewers of a cloud are told.
fn radius(a: &mut Arena, cloud: Entity) -> f32 {
    let metadata = a.world().get::<EntityMetadata>(cloud).unwrap();
    match metadata.get(ids::DATA_RADIUS) {
        Some(DataItemEntryPayload::DataItemFloatPayload(radius)) => radius.value,
        other => panic!("{other:?}"),
    }
}

fn health(a: &mut Arena, mob: Entity) -> f32 {
    a.world().get::<Health>(mob).unwrap().current
}

fn sits(a: &mut Arena, dragon: Entity) -> bool {
    let flags = a.world().get::<ActorFlags>(dragon).unwrap();
    flags.get(actor_flags::SITTING).unwrap()
}

fn hit(damage: f32, cause: ActorDamageCause, attacker: Option<Entity>) -> combat::Hit {
    combat::Hit {
        damage,
        cause,
        attacker,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}

fn block_name(a: &mut Arena, pos: IVec3) -> String {
    let world = a.world();
    let state = world.block_at(pos).unwrap();
    let entry = world.registry().get_by_runtime_id(state).unwrap();
    entry.string_id.clone()
}

/// `health`, `movement`, `collision_box`, `fire_immune` and the native actor data
/// against the BDS summon.
#[test]
fn a_dragons_add_actor_matches_the_native_summon() {
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.71/operator/summons/ender_dragon.bin"
    ));
    let mut a = island(1, GameMode::Creative);
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    let dragon = a.adult(DRAGON, feet);
    assert_add_actor_matches(a.world(), DRAGON, dragon, &native);
}

/// `behavior.dragonholdingpattern`, `behavior.dragonlanding`,
/// `behavior.dragonscanning`, `behavior.dragontakeoff`, `on_start_landing`,
/// `on_start_takeoff`, `flying_speed`: a dragon nobody disturbs flies around the
/// place it appeared at, comes down there with its sitting group, and with nobody
/// near leaves after five seconds, its flying group back.
#[test]
fn a_dragon_flies_rounds_perches_and_leaves_again() {
    let mut a = island(2, GameMode::Creative);
    let dragon = a.adult(DRAGON, CENTRE + DVec3::Y * 20.0);
    a.ticks(2);
    assert_eq!(phase(&mut a, dragon), Phase::Circling);
    let (mut highest, mut farthest) = (0.0f64, 0.0f64);
    let down = until(&mut a, |a| {
        let feet = a.feet(dragon);
        highest = highest.max(feet.y);
        farthest = farthest.max((feet - CENTRE).with_y(0.0).length());
        phase(a, dragon).perched()
    });
    assert!(down && highest > SURFACE + 8.0, "{down}, up to {highest}");
    assert!((25.0..90.0).contains(&farthest), "{farthest} blocks away");
    let perch = a.feet(dragon);
    assert!(perch.distance(CENTRE) < 1.0, "{perch}");
    assert!(sits(&mut a, dragon));
    assert!(a.world().get::<DragonLanding>(dragon).is_some());
    assert!(a.world().get::<DragonHoldingPattern>(dragon).is_none());

    a.ticks(90);
    assert_eq!(a.feet(dragon), perch, "it sits still");
    a.ticks(20);
    assert!(!phase(&mut a, dragon).perched() && !sits(&mut a, dragon));
    assert!(a.world().get::<DragonHoldingPattern>(dragon).is_some());
    let up = until(&mut a, |a| phase(a, dragon) == Phase::Circling);
    assert!(up, "{:?}", phase(&mut a, dragon));
    let feet = a.feet(dragon);
    assert!(feet.distance(CENTRE) > 9.0, "{feet}");
}

/// What a dragon that has just perched shows until it leaves, as
/// `bds-1.26.51-perch.json` has it: in ticks after the last move of its landing.
fn perch_rows(a: &mut Arena, dragon: Entity) -> Vec<(i64, String)> {
    let perch = a.feet(dragon);
    let mut known: HashSet<Entity> = all(a, CLOUD).into_iter().collect();
    let mut rows = Vec::new();
    let mut target = 0;
    a.packets();
    // The first tick in which it stood still is over.
    for tick in 2..1200 {
        a.ticks(1);
        let mut shown = |what: &str| rows.push((tick, what.to_owned()));
        for packet in a.packets() {
            match packet {
                McpePacketData::LevelSoundEventPacket(sound) => match &*sound.sound_event {
                    "mob.warning" => shown("warning"),
                    "mad" => shown("growl"),
                    _ => {}
                },
                McpePacketData::ActorEventPacket(event)
                    if event.event_id == EnumsActorEvent::Puke =>
                {
                    shown("puff");
                }
                _ => {}
            }
        }
        for cloud in all(a, CLOUD) {
            if known.insert(cloud) {
                shown("cloud");
                let away = (a.feet(cloud) - perch).with_y(0.0).length();
                assert!((7.4..9.5).contains(&away), "{away}");
            }
        }
        let metadata = a.world().get::<EntityMetadata>(dragon).unwrap();
        let now = match metadata.get(ids::TARGET) {
            Some(DataItemEntryPayload::DataItemInt64Payload(id)) => id.value,
            other => panic!("{other:?}"),
        };
        if now != target {
            target = now;
            shown(if now == 0 { "no target" } else { "target" });
        }
        if a.feet(dragon) != perch {
            shown("off");
            break;
        }
    }
    rows.sort();
    rows
}

/// `behavior.dragonscanning`, `behavior.dragonflaming`, `behavior.dragontakeoff`: a
/// perch goes tick for tick as on BDS, with a player beside it and with one too far
/// off to breathe at.
#[test]
fn a_perch_goes_tick_by_tick_as_on_bds() {
    let native: serde_json::Value =
        serde_json::from_str(include_str!("../../dragon/testdata/bds-1.26.51-perch.json")).unwrap();
    for (run, away) in [("near", 13.0), ("far", 24.0)] {
        let mut a = island(17, GameMode::Survival);
        a.move_player(CENTRE + DVec3::X * away);
        let dragon = perched(&mut a);
        let ours = perch_rows(&mut a, dragon);
        let rows = native[run].as_array().unwrap().iter();
        let mut rows: Vec<(i64, String)> = rows
            .map(|row| {
                (
                    row[0].as_i64().unwrap(),
                    row[1].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        rows.sort();
        assert_eq!(ours, rows, "{run}");
    }
}

/// `behavior.dragonflaming`: with a player near its perch it breathes four times
/// and takes off. Each breath leaves a cloud that harms who is in it, not the
/// dragon, and that fills a bottle.
#[test]
fn a_perched_dragon_breathes_four_clouds_that_can_be_bottled() {
    let mut a = island(3, GameMode::Survival);
    a.move_player(CENTRE + DVec3::X * 14.0);
    let dragon = perched(&mut a);
    // Its fireballs left some on the way.
    let before = all(&mut a, CLOUD);
    let mut clouds: Vec<Entity> = Vec::new();
    let mut cow = None;
    let mut harmed = false;
    for _ in 0..1200 {
        a.ticks(1);
        for cloud in all(&mut a, CLOUD) {
            if clouds.contains(&cloud) || before.contains(&cloud) {
                continue;
            }
            clouds.push(cloud);
            let bds = native_of_1_26_51(include_bytes!(
                "../../dragon/testdata/bds-1.26.51-breath-cloud.bin"
            ));
            assert_add_actor_matches(a.world(), CLOUD, cloud, &bds);
            if cow.is_none() {
                let at = a.feet(cloud);
                assert_eq!(at.y, SURFACE, "it lies on the ground");
                cow = Some(tough(&mut a, COW, at));
            }
        }
        if let Some(cow) = cow {
            let hurt = a.world().get::<LastHurt>(cow);
            harmed |= hurt.is_some_and(|hurt| hurt.cause == ActorDamageCause::Magic);
        }
        if !phase(&mut a, dragon).perched() {
            break;
        }
    }
    assert_eq!(clouds.len(), 4, "{clouds:?}");
    assert!(harmed, "the cloud harms who is in it");
    assert_eq!(health(&mut a, dragon), 200.0);
}

/// `minecraft:glass_bottle` used beside a dragon's cloud becomes dragon's breath
/// and takes half a block off the cloud; away from it nothing happens.
#[test]
fn a_bottle_takes_breath_from_a_dragons_cloud() {
    let mut a = island(4, GameMode::Survival);
    let player = a.player;
    let dragon = a.adult(DRAGON, CENTRE + DVec3::Y * 40.0);
    let breath = Breath {
        radius: 5.0,
        ticks: 400,
        colour: -1,
    };
    let at = CENTRE + DVec3::X * 30.0;
    breathe(a.world(), dragon, at, &breath);
    let cloud = all(&mut a, CLOUD)[0];
    a.hold("minecraft:glass_bottle", 2);
    let fill = |a: &mut Arena, away: f64| {
        a.move_player(at + DVec3::Z * away);
        let mut uses = a.world().get_resource_or_init::<ItemUseQueue>();
        uses.0.push((player, UseRequest::UseAir));
        a.ticks(1);
        let slots = a.world().get::<MainInventory>(player).unwrap();
        let count = |name: &str| -> u32 {
            let named = slots.0.slots().iter().filter(|s| s.item_id() == name);
            named.map(|stack| u32::from(stack.count)).sum()
        };
        (
            count("minecraft:glass_bottle"),
            count("minecraft:dragon_breath"),
        )
    };
    assert_eq!(fill(&mut a, 9.0), (2, 0), "out of reach");
    assert_eq!(fill(&mut a, 6.0), (1, 1));
    assert_eq!(fill(&mut a, 6.0), (0, 2));
    assert_eq!(radius(&mut a, cloud), 4.0);
}

/// `behavior.dragonstrafeplayer`, `shooter` and `dragon_fireball`'s `projectile`:
/// it spits a fireball at a player, from where BDS's start, which breaks into a
/// cloud of its breath.
#[test]
fn a_dragon_spits_fireballs_that_leave_clouds() {
    let mut a = island(5, GameMode::Survival);
    let dragon = a.adult(DRAGON, CENTRE + DVec3::Y * 20.0);
    let mut fireball = None;
    let (mut before, mut feet) = (DVec3::ZERO, DVec3::ZERO);
    let spat = until(&mut a, |a| {
        (before, feet) = (feet, a.feet(dragon));
        fireball = all(a, FIREBALL).first().copied();
        fireball.is_some()
    });
    assert!(spat, "{:?}", phase(&mut a, dragon));
    let fireball = fireball.unwrap();
    let recorded: serde_json::Value =
        serde_json::from_str(include_str!("../../dragon/testdata/bds-1.26.51-perch.json")).unwrap();
    let muzzle = [0usize, 1].map(|at| recorded["muzzles"][0][at].as_f64().unwrap());
    // It may have flown on in its first tick.
    let flown = a.world().get::<Velocity>(fireball).unwrap().0;
    let now = a.feet(fireball);
    let started = [0.0, 1.0].into_iter().any(|ticks| {
        let from = now - flown * ticks - before;
        (from.y - muzzle[0]).abs() < 0.05 && (from.with_y(0.0).length() - muzzle[1]).abs() < 0.05
    });
    assert!(started, "{now} by {flown}, the dragon at {before}");
    let flight = *a.world().get::<ProjectileFlight>(fireball).unwrap();
    assert_eq!(flight.owner, Some(dragon));
    let speed = a.world().get::<Velocity>(fireball).unwrap().0.length();
    assert!((1.0..1.6).contains(&speed), "{speed}: its power is 1.3");
    // It drifts for a tick, and then its rounds begin anew.
    assert_eq!(phase(&mut a, dragon), Phase::Spent(true));
    a.ticks(1);
    assert_eq!(phase(&mut a, dragon), Phase::Spent(false));
    a.ticks(1);
    assert_eq!(phase(&mut a, dragon), Phase::Circling);
    let burst = (0..200).any(|_| {
        a.ticks(1);
        a.world().get_entity(fireball).is_err()
    });
    assert!(burst);
    let clouds = all(&mut a, CLOUD);
    assert!(!clouds.is_empty());
    let bds = native_of_1_26_51(include_bytes!(
        "../../dragon/testdata/bds-1.26.51-fireball-cloud.bin"
    ));
    assert_add_actor_matches(a.world(), CLOUD, clouds[0], &bds);
}

/// `behavior.dragonchargeplayer`: with nobody near its perch it takes off and flies
/// its rounds. It never charges at a player farther off, as BDS 1.26.71 did in none of
/// 514 takeoffs.
#[test]
fn a_dragon_leaves_its_perch_without_charging_at_a_far_player() {
    let mut a = island(6, GameMode::Survival);
    let player = CENTRE + DVec3::X * 45.0;
    a.move_player(player);
    let dragon = perched(&mut a);
    assert!(until(&mut a, |a| phase(a, dragon) == Phase::TakingOff));
    let mut nearest = f64::INFINITY;
    let over = until(&mut a, |a| {
        nearest = nearest.min(a.feet(dragon).distance(player));
        phase(a, dragon) == Phase::Circling
    });
    assert!(over && nearest > 30.0, "{over}, {nearest} blocks off");
}

/// A blow counts a quarter and one more, on the head too.
/// Mobs, falls and fire do nothing, explosions do, and a player who reaches its
/// box but none of its parts misses.
#[test]
fn what_hurts_a_dragon_depends_on_who_hits_it_where() {
    let mut a = island(7, GameMode::Survival);
    a.hold("minecraft:diamond_sword", 1);
    let player = a.player;
    // At yaw 0 it looks north: its head is 6.5 blocks that way.
    let eye = |x: f64, y: f64, z: f64| CENTRE + DVec3::new(x, y, z);
    let mut blow = |from: DVec3, yaw: f32, pitch: f32| {
        let dragon = a.adult(DRAGON, CENTRE);
        let world = a.world();
        world
            .entity_mut(player)
            .insert((Position(from), Rotation::new(yaw, pitch)));
        combat::player_attack(world, player, dragon, &Default::default());
        let lost = 200.0 - world.get::<Health>(dragon).unwrap().current;
        world.despawn(dragon);
        lost
    };
    let head = blow(eye(0.0, 0.5, -5.5), 180.0, 0.0);
    let body = blow(eye(0.0, 5.0, -0.5), 0.0, 90.0);
    // BDS 1.26.71: 3 of a diamond sword's 8, 46 blows of 46.
    assert_eq!((head, body), (3.0, 3.0));
    // Its own place counts for the reach, not its box, 13 wide.
    let aside = blow(eye(-6.4, 0.2, -11.5), 0.0, 0.0);
    assert_eq!(aside, 0.0);

    let dragon = a.adult(DRAGON, CENTRE);
    let cow = a.adult(COW, CENTRE + DVec3::X * 30.0);
    use ActorDamageCause as Cause;
    for (cause, by, lost) in [
        (Cause::EntityAttack, Some(cow), 0.0),
        (Cause::Projectile, Some(cow), 0.0),
        (Cause::Fall, None, 0.0),
        (Cause::Lava, None, 0.0),
        (Cause::Suffocation, None, 0.0),
        (Cause::EntityExplosion, None, 6.0),
        (Cause::Override, None, 20.0),
    ] {
        let world = a.world();
        world.entity_mut(dragon).remove::<combat::HurtTimer>();
        let lost_now = combat::hurt_mob(world, dragon, hit(20.0, cause, by));
        assert_eq!(lost_now, lost, "{cause:?}");
    }

    // `damage_sensor`: a fall does nothing even with a player behind it.
    let world = a.world();
    let fall = hit(20.0, Cause::Fall, Some(player));
    world.entity_mut(dragon).remove::<combat::HurtTimer>();
    assert_eq!(combat::hurt_mob(world, dragon, fall), 0.0);
    world.entity_mut(dragon).remove::<DamageSensorConfig>();
    assert_eq!(combat::hurt_mob(world, dragon, fall), 6.0);
}

/// On its perch a dragon shrugs off arrows, and flies up once it lost a quarter
/// of its health.
#[test]
fn a_perched_dragon_shrugs_off_arrows_and_is_driven_off_by_blows() {
    let mut a = island(8, GameMode::Creative);
    let player = a.player;
    let dragon = perched(&mut a);
    let arrow = hit(20.0, ActorDamageCause::Projectile, Some(player));
    assert_eq!(combat::hurt_mob(a.world(), dragon, arrow), 0.0);
    for (damage, stays) in [(100.0, true), (100.0, false)] {
        let world = a.world();
        world.entity_mut(dragon).remove::<combat::HurtTimer>();
        let blow = hit(damage, ActorDamageCause::EntityAttack, Some(player));
        assert_eq!(combat::hurt_mob(world, dragon, blow), 26.0);
        a.ticks(1);
        assert_eq!(phase(&mut a, dragon).perched(), stays);
    }
    let arrow = hit(20.0, ActorDamageCause::Projectile, Some(player));
    a.world().entity_mut(dragon).remove::<combat::HurtTimer>();
    assert_eq!(combat::hurt_mob(a.world(), dragon, arrow), 6.0);
}

/// A crystal heals the perched dragons it heals on BDS, the nearest it does not and the
/// farthest it does 0.1 of a block apart, a point every half second.
#[test]
fn a_crystal_heals_a_dragon_as_far_as_on_bds() {
    let native = touched();
    let rows = native["heal"].as_array().unwrap();
    assert_eq!(rows.len(), 12);
    for row in rows {
        let at = |index: usize| row[index].as_f64().unwrap();
        let mut a = island(9, GameMode::Creative);
        let dragon = perched(&mut a);
        let place = a.feet(dragon) + DVec3::new(at(0), at(1), at(2));
        a.world().spawn((Position(place), HealsDragons));
        a.world().get_mut::<Health>(dragon).unwrap().current = 100.0;
        a.ticks(90);
        let healed = health(&mut a, dragon) - 100.0;
        if row[3].as_bool().unwrap() {
            assert!((4.0..=9.0).contains(&healed), "{healed} for {row}");
        } else {
            assert_eq!(healed, 0.0, "{row}");
        }
    }
}

/// A dragon flying its rounds does not turn on who destroys a crystal: on BDS none of
/// 35 did.
#[test]
fn a_lost_crystal_provokes_no_dragon() {
    let mut a = island(20, GameMode::Survival);
    a.move_player(CENTRE + DVec3::X * 70.0);
    let player = a.player;
    let dragon = a.adult(DRAGON, CENTRE + DVec3::Y * 20.0);
    let crystal = crystal_at(&mut a, CENTRE + DVec3::Z * 40.0);
    assert!(until(&mut a, |a| phase(a, dragon) == Phase::Circling));
    let blow = hit(1.0, ActorDamageCause::EntityAttack, Some(player));
    crate::entity::end_crystal::burst(a.world(), crystal, &blow);
    a.ticks(3);
    assert_eq!(phase(&mut a, dragon), Phase::Circling);
}

/// A dragon breaks what its head, neck and body come through, without drops,
/// but not obsidian or bedrock, and nothing without `mobGriefing`. A cow that stands
/// under it as it lands comes to no harm.
#[test]
fn a_landing_dragon_clears_its_perch_and_spares_who_stands_there() {
    let cells = [
        (IVec3::new(1, 64, 1), "minecraft:dirt"),
        (IVec3::new(-1, 64, 0), "minecraft:oak_planks"),
        (IVec3::new(0, 64, 1), "minecraft:obsidian"),
        (IVec3::new(1, 64, -1), "minecraft:bedrock"),
    ];
    for griefing in [true, false] {
        let mut a = island(10, GameMode::Creative);
        a.world().resource_mut::<GameRules>().mob_griefing = griefing;
        let cow = tough(&mut a, COW, CENTRE + DVec3::X * 4.0);
        for (pos, name) in cells {
            a.set_block(pos, name);
        }
        a.take_drops();
        perched(&mut a);
        for (index, (pos, name)) in cells.into_iter().enumerate() {
            let left = if griefing && index < 2 {
                "minecraft:air"
            } else {
                name
            };
            assert_eq!(block_name(&mut a, pos), left, "{griefing}");
        }
        let drops = a.take_drops();
        assert!(drops.is_empty(), "{drops:?}");
        assert_eq!(health(&mut a, cow), 10_000.0);
    }
}

fn touched() -> serde_json::Value {
    serde_json::from_str(include_str!("../../dragon/testdata/bds-1.26.71-touch.json")).unwrap()
}

/// What a dragon that just appeared does to the players around it in its first tick and
/// in its second, as on BDS: its wings strike at once, for as much, and throw them as far
/// and the same way; its bite comes a tick later.
#[test]
fn a_dragons_wings_and_bite_strike_players_as_on_bds() {
    let native = touched();
    let rows = native["touch"].as_array().unwrap();
    assert_eq!(rows.len(), 80);
    let mut a = island(18, GameMode::Survival);
    let player = a.player;
    let feet = CENTRE + DVec3::Y * 20.0;
    for row in rows {
        let at = |index: usize| row[index].as_f64().unwrap();
        let stands = feet + DVec3::new(at(1), at(2), -at(0));
        a.move_player(stands);
        let world = a.world();
        world.entity_mut(player).remove::<combat::HurtTimer>();
        world.get_mut::<Health>(player).unwrap().current = 1000.0;
        let dragon = a.adult(DRAGON, feet);
        a.packets();
        let took = (0..3).any(|_| {
            a.ticks(1);
            a.feet(dragon) != feet
        });
        assert!(took);
        let lost = 1000.0 - f64::from(health(&mut a, player));
        assert_eq!(lost, at(3), "first tick, {row}");
        if let Some(push) = row.get(5) {
            let packets = a.packets();
            let pushed = packets.iter().find_map(|packet| match packet {
                McpePacketData::SetActorMotionPacket(motion) => Some(motion.motion.clone()),
                _ => None,
            });
            let pushed = pushed.unwrap_or_else(|| panic!("no push for {row}"));
            let along = |index: usize| push[index].as_f64().unwrap();
            for (ours, theirs) in [
                (pushed.x, along(0)),
                (pushed.y, along(1)),
                (pushed.z, along(2)),
            ] {
                assert!(
                    (f64::from(ours) - theirs).abs() < 0.02,
                    "{pushed:?} for {row}"
                );
            }
            a.move_player(stands + DVec3::new(along(0), along(1), along(2)));
        }
        a.ticks(1);
        let lost = 1000.0 - f64::from(health(&mut a, player)) - lost;
        assert_eq!(lost, at(4), "second tick, {row}");
        a.world().despawn(dragon);
    }
}

fn crystal_at(a: &mut Arena, feet: DVec3) -> Entity {
    spawn_mob(
        a.world(),
        "minecraft:ender_crystal",
        feet,
        0.0,
        SpawnCause::Spawned,
    )
    .unwrap()
}

/// What a crystal beside, over and inside a dragon takes of it.
#[test]
fn a_crystals_blast_takes_of_a_dragon_what_it_takes_on_bds() {
    let native = touched();
    let rows = native["blast"].as_array().unwrap();
    assert_eq!(rows.len(), 20);
    let mut a = island(19, GameMode::Creative);
    let player = a.player;
    let feet = CENTRE + DVec3::Y;
    for row in rows {
        let at = |index: usize| row[index].as_f64().unwrap();
        let dragon = a.adult(DRAGON, feet);
        // BDS's dragon had flown 0.06 of a block north by then.
        let crystal = crystal_at(&mut a, feet + DVec3::new(at(0), at(1), at(2) + 0.06));
        let world = a.world();
        let blow = hit(1.0, ActorDamageCause::EntityAttack, Some(player));
        crate::entity::end_crystal::burst(world, crystal, &blow);
        let lost = 200.0 - f64::from(health(&mut a, dragon));
        assert!((lost - at(3)).abs() < 0.07, "{lost} for {row}");
        a.world().despawn(dragon);
    }
}

/// `on_death`, `behavior.dragondeath`, `boss`: `/kill` lets a dragon die where it
/// is, as on BDS 1.26.51, in flight and on its perch: for ten seconds, its bar still
/// shown, and with its experience in the orbs and the ticks BDS leaves it in; 12,000
/// for a world's first, 500 for the others.
#[test]
fn a_dragon_dies_where_it_is_and_pays_as_on_bds() {
    let native: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-dragon-death.json")).unwrap();
    let runs = native["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 2);
    for (down, experience) in [(false, FIRST_EXPERIENCE), (true, LATER_EXPERIENCE)] {
        let mut a = island(11, GameMode::Creative);
        a.move_player(CENTRE + DVec3::X * 60.0);
        let dragon = a.adult(DRAGON, CENTRE + DVec3::new(20.0, 25.0, 0.0));
        let stage = Stage {
            centre: CENTRE,
            experience,
        };
        dragon::enter(a.world(), dragon, stage);
        a.ticks(30);
        assert!(!down || until(&mut a, |a| phase(a, dragon).perched()));
        assert!(a.world().get::<OnDeath>(dragon).is_some());
        let blow = hit(1000.0, ActorDamageCause::Override, None);
        combat::hurt_mob(a.world(), dragon, blow);
        assert!(a.world().get::<Dead>(dragon).is_some());
        a.packets();

        let feet = a.feet(dragon);
        let mut known = HashSet::new();
        let mut payments: Vec<(i64, Vec<u32>)> = Vec::new();
        let gone = (0..=210i64).find(|&tick| {
            a.ticks(1);
            let world = a.world();
            let mut orbs = world.query::<(Entity, &XpOrb)>();
            let mut fresh: Vec<u32> = orbs
                .iter(world)
                .filter(|(orb, _)| known.insert(*orb))
                .map(|(_, orb)| orb.value)
                .collect();
            if !fresh.is_empty() {
                fresh.sort_unstable();
                fresh.reverse();
                payments.push((tick, fresh));
            }
            let there = a.world().get_entity(dragon).is_ok();
            assert!(!there || a.feet(dragon) == feet, "it moved in tick {tick}");
            !there
        });
        assert_eq!(gone, Some(200), "ticks after its event");
        let paid: u32 = payments.iter().flat_map(|(_, orbs)| orbs).sum();
        assert_eq!(paid, experience);

        let packets = a.packets();
        let deaths = packets
            .iter()
            .filter(|packet| {
                matches!(packet, McpePacketData::ActorEventPacket(event)
                    if event.event_id == EnumsActorEvent::Death)
            })
            .count();
        assert_eq!(deaths, 1);
        let heard = packets.iter().find_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) if &*sound.sound_event == "death" => {
                Some(f64::from(sound.position.y) - feet.y)
            }
            _ => None,
        });
        assert!(
            heard.is_some_and(|up| (up - 2.0).abs() < 1.0e-3),
            "{heard:?}"
        );
        let bars: Vec<f32> = packets
            .iter()
            .filter_map(|packet| match packet {
                McpePacketData::BossEventPacket(bar) => {
                    assert_eq!(bar.event_type, BarEvent::Add);
                    Some(bar.health_percent)
                }
                _ => None,
            })
            .collect();
        assert!(bars.len() >= 9 && bars.iter().all(|&left| left == 0.0));

        for run in runs {
            assert_eq!(run["event"], 3, "the id of `Death`");
            assert_eq!(run["moves_after"], 0);
            let gone = run["gone_tick"].as_i64().unwrap();
            assert!((200..=201).contains(&gone));
            let up = run["sound_at"][1].as_f64().unwrap() - run["feet"][1].as_f64().unwrap();
            assert!((up - 2.0).abs() < 1.0e-9);
            let orbs = run["orbs"].as_array().unwrap();
            let total: i64 = orbs
                .iter()
                .flat_map(|payment| payment[1].as_array().unwrap())
                .map(|value| value.as_i64().unwrap())
                .sum();
            assert_eq!(total, i64::from(FIRST_EXPERIENCE));
            let when = |payment: &serde_json::Value| payment[0].as_i64().unwrap();
            assert_eq!(
                orbs.iter().map(when).collect::<Vec<_>>(),
                payments
                    .iter()
                    .map(|(tick, _)| tick - 200)
                    .collect::<Vec<_>>()
            );
            if experience == FIRST_EXPERIENCE {
                // Orbs merged before the world was saved, so some are worth more.
                let largest = orbs.last().unwrap()[1][0].as_i64().unwrap();
                let ours = i64::from(payments.last().unwrap().1[0]);
                assert!((ours..=ours + 1).contains(&largest), "{largest}, {ours}");
            }
        }
        if experience == FIRST_EXPERIENCE {
            let whole = serde_json::json!(payments[1].1);
            assert_eq!(
                runs[1]["orbs"][1][1], whole,
                "a payment none of which merged"
            );
        }
    }
}

/// The client of the player whose blow kills a dragon is told of a killed mob and of a
/// killed boss, each once and as BDS tells it.
#[test]
fn a_dragons_killer_is_told_of_it() {
    let mut a = island(17, GameMode::Creative);
    a.move_player(CENTRE + DVec3::X * 60.0);
    let player = a.player;
    let dragon = a.adult(DRAGON, CENTRE + DVec3::new(20.0, 25.0, 0.0));
    let stage = Stage {
        centre: CENTRE,
        experience: LATER_EXPERIENCE,
    };
    dragon::enter(a.world(), dragon, stage);
    a.ticks(5);
    let blow = combat::Hit {
        by_player: true,
        ..hit(1000.0, ActorDamageCause::EntityAttack, Some(player))
    };
    combat::hurt_mob(a.world(), dragon, blow);
    assert!(a.world().get::<Dead>(dragon).is_some());
    a.ticks(5);
    let told = crate::server::game::telemetry::tests::told_as_bds(&a.packets());
    assert_eq!(told, ["MobKilled", "BossKilled"]);
}

/// One that is struck down flies to its centre first, with a last point of health,
/// and dies there, as on BDS.
#[test]
fn a_dragon_struck_down_flies_to_its_centre_to_die() {
    let native: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-dragon-death.json")).unwrap();
    let native = &native["blow"];
    let mut a = island(16, GameMode::Creative);
    a.move_player(CENTRE + DVec3::X * 60.0);
    let player = a.player;
    let dragon = a.adult(DRAGON, CENTRE + DVec3::new(-38.0, 40.0, 14.0));
    let stage = Stage {
        centre: CENTRE,
        experience: FIRST_EXPERIENCE,
    };
    dragon::enter(a.world(), dragon, stage);
    a.ticks(5);
    let blow = hit(1000.0, ActorDamageCause::EntityAttack, Some(player));
    combat::hurt_mob(a.world(), dragon, blow);
    a.packets();

    let (mut events, mut bars, mut orbs) = (Vec::new(), Vec::new(), Vec::new());
    let mut known = HashSet::new();
    let mut lay: Option<DVec3> = None;
    let gone = (0..600i64).find(|&tick| {
        a.ticks(1);
        for packet in a.packets() {
            match packet {
                McpePacketData::ActorEventPacket(event) => match event.event_id {
                    EnumsActorEvent::Death => events.push((tick, 3)),
                    EnumsActorEvent::DragonStartDeathAnim => events.push((tick, 37)),
                    _ => {}
                },
                McpePacketData::BossEventPacket(bar) => {
                    let share = f64::from(bar.health_percent);
                    if bars
                        .last()
                        .is_none_or(|last: &f64| (last - share).abs() > 1.0e-4)
                    {
                        bars.push(share);
                    }
                }
                _ => {}
            }
        }
        let world = a.world();
        let mut all = world.query::<(Entity, &XpOrb)>();
        let fresh = all
            .iter(world)
            .filter(|(orb, _)| known.insert(*orb))
            .count();
        if fresh > 0 {
            orbs.push((tick, fresh as i64));
        }
        if world.get_entity(dragon).is_err() {
            return true;
        }
        if matches!(phase(&mut a, dragon), Phase::Fading(_)) {
            let feet = a.feet(dragon);
            assert_eq!(*lay.get_or_insert(feet), feet, "it stays there");
        }
        false
    });
    let gone = gone.expect("it dies");
    let lay = lay.unwrap();
    assert!(lay.distance(CENTRE) <= 10.0, "{lay}");
    let [(0, 3), (0, 3), (fades, 37)] = events[..] else {
        panic!("{events:?}");
    };
    let kinds = native["events"].as_array().unwrap().iter();
    assert!(kinds.map(|event| event[1].as_i64().unwrap()).eq([3, 3, 37]));
    let shares = native["bars"].as_array().unwrap();
    assert_eq!(bars.len(), shares.len(), "{bars:?}");
    for (ours, theirs) in bars.iter().zip(shares) {
        assert!((ours - theirs.as_f64().unwrap()).abs() < 1.0e-4, "{bars:?}");
    }
    // From its last event on, in ticks and orbs.
    let native_fades = native["events"][2][0].as_i64().unwrap();
    let near = |ours: i64, theirs: &serde_json::Value| {
        let theirs = theirs.as_i64().unwrap() - native_fades;
        assert!(
            (ours - fades - theirs).abs() <= 1,
            "{ours} - {fades}, {theirs}"
        );
    };
    near(gone, &native["gone_tick"]);
    let payments = native["orbs"].as_array().unwrap();
    assert_eq!(orbs.len(), payments.len(), "{orbs:?}");
    for ((tick, count), theirs) in orbs.iter().zip(payments) {
        near(*tick, &theirs[0]);
        assert_eq!(*count, theirs[1].as_i64().unwrap());
    }
}

/// A dragon never flies where nothing is loaded, though its rounds would take it
/// there: nothing would save it.
#[test]
fn a_dragon_turns_back_where_nothing_is_loaded() {
    let mut a = island_of(14, GameMode::Creative, 2);
    let dragon = a.adult(DRAGON, CENTRE + DVec3::Y * 20.0);
    let mut nearest = f64::INFINITY;
    let border = until(&mut a, |a| {
        let feet = a.feet(dragon);
        assert!(
            feet.x >= -32.0 && feet.x < 48.0 && feet.z >= -32.0 && feet.z < 48.0,
            "{feet}"
        );
        nearest = nearest.min(feet.x + 32.0).min(48.0 - feet.x);
        nearest = nearest.min(feet.z + 32.0).min(48.0 - feet.z);
        nearest < 2.0
    });
    assert!(border, "it came to the border: {nearest}");
    let down = until(&mut a, |a| phase(a, dragon).perched());
    assert!(down, "{:?}", phase(&mut a, dragon));
}

/// `minecraft:ender_dragon` is sent to a player far beyond the range of other
/// actors, who sees its bar as far as its `hud_range`.
#[test]
fn a_far_player_sees_the_dragon_and_its_bar() {
    let mut a = island(15, GameMode::Creative);
    a.adult(DRAGON, CENTRE + DVec3::Y * 20.0);
    a.adult(COW, CENTRE);
    a.move_player(CENTRE + DVec3::X * 90.0);
    a.packets();
    a.ticks(25);
    let packets = a.packets();
    let sent = |name: &str| {
        packets.iter().any(|packet| {
            matches!(packet, McpePacketData::AddActorPacket(actor)
                if &*actor.actor_type == name)
        })
    };
    assert!(sent(DRAGON) && !sent(COW));
    let bar = |packet: &McpePacketData| matches!(packet, McpePacketData::BossEventPacket(_));
    assert!(packets.iter().any(bar));
}

/// A dragon saved on its perch lands there again, one saved in flight flies on.
#[test]
fn a_restored_dragon_goes_on_by_its_groups() {
    for down in [true, false] {
        let mut a = island(12, GameMode::Creative);
        let dragon = if down {
            perched(&mut a)
        } else {
            let dragon = a.adult(DRAGON, CENTRE + DVec3::Y * 20.0);
            a.ticks(20);
            dragon
        };
        a.ticks(1);
        a.world().get_mut::<Health>(dragon).unwrap().current = 77.0;
        let world = a.world();
        let record = persistence::encode_for_tests(world, dragon);
        world.despawn(dragon);
        let dragon = persistence::restore_mob(world, &record).unwrap();
        assert_eq!(health(&mut a, dragon), 77.0);
        a.ticks(3);
        let after = phase(&mut a, dragon);
        if down {
            let back = until(&mut a, |a| phase(a, dragon).perched());
            assert!(back, "{after:?}");
            assert!(a.feet(dragon).distance(CENTRE) < 3.0);
        } else {
            assert_eq!(after, Phase::Circling);
        }
    }
}

/// `minecraft:dragon_egg`: a click or a survival player's hit, also one that goes
/// on from another block, sends it to another place, with its particles, and there
/// it falls to the ground.
#[test]
fn a_dragon_egg_teleports_when_it_is_used_or_hit() {
    let start = IVec3::new(2, 64, 2);
    let stone = block("minecraft:stone");
    use EnumsPlayerActionType::{ContinueDestroyBlock, StartDestroyBlock};
    let beside = IVec3::new(3, 63, 2);
    let click: &[(EnumsPlayerActionType, IVec3)] = &[];
    let punch = [(StartDestroyBlock, start)];
    let go_on = [(StartDestroyBlock, beside), (ContinueDestroyBlock, start)];
    for hits in [click, &punch, &go_on] {
        let mut a = arena_of(13, Difficulty::Normal, GameMode::Survival, 2, |pos| {
            (pos.y < 63).then_some(stone)
        });
        a.move_player(DVec3::new(4.5, SURFACE, 2.5));
        a.set_block(start, "minecraft:dragon_egg");
        a.packets();
        let position = |pos: IVec3| BlockPos {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        };
        let action = if hits.is_empty() {
            BlockAction::BlockClick(jolyne::valentine::ItemUseInventoryTransaction {
                position: position(start),
                face: 1,
                ..Default::default()
            })
        } else {
            let action = |(kind, pos): &(EnumsPlayerActionType, IVec3)| {
                jolyne::valentine::PlayerBlockActionData {
                    player_action_type: *kind,
                    position: position(*pos),
                    facing: 1,
                }
            };
            BlockAction::AuthInputActions(hits.iter().map(action).collect())
        };
        let player = a.player;
        a.world()
            .resource_mut::<BlockPacketQueue>()
            .0
            .push((player, action));
        a.ticks(1);
        assert_eq!(block_name(&mut a, start), "minecraft:air", "{hits:?}");
        let trails = a
            .packets()
            .iter()
            .filter(|packet| {
                matches!(packet, McpePacketData::LevelEventPacket(event)
                    if event.event_id == 2010)
            })
            .count();
        assert_eq!(trails, 1);
        a.ticks(100);
        let mut eggs = Vec::new();
        for x in -16..=18 {
            for z in -16..=18 {
                for y in 56..80 {
                    let pos = IVec3::new(x, y, z);
                    if block_name(&mut a, pos) == "minecraft:dragon_egg" {
                        eggs.push(pos);
                    }
                }
            }
        }
        let [egg] = eggs[..] else {
            panic!("{eggs:?}");
        };
        assert!(egg != start && egg.y == 64, "{egg}");
    }
}
