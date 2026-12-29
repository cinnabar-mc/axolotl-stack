//! The shulker and its bullet: its summon against BDS 1.26.51's, and what the shell, the
//! shot and the copies do against BDS 1.26.71 (`testdata/bds-1.26.71-shulkers.json`, how
//! it was measured: `docs/research/shulker-bds-1.26.71.md`).

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    ActorRuntimeId, DataItemEntryPayload,
    EnumsItemUseOnActorInventoryTransactionActionType as ActionType,
    ItemUseOnActorInventoryTransaction,
};
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids};
use serde::Deserialize;
use unastar_data::actor_components::body::ActorDamageCause;

use super::drowned::pool;
use super::facets::{Arena, SURFACE, arena_of};
use super::hostile::{assert_add_actor_matches, native};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{
    AirSupply, EffectType, Effects, GameMode, Health, Position, RuntimeId, Velocity,
};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::combat::ranged::shoot;
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::interaction::actions::MobActionQueue;
use crate::entity::mob::life::shulker::{Shell, holds, holds_at, is_shut, teleport};
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::state::{AttackTarget, Dead};
use crate::entity::mob::*;
use crate::entity::projectile::ProjectileFlight;
use crate::entity::projectile::homing::{Homing, follow_recorded};
use crate::entity::riding::{Boarding, mount, mount_of};
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::block_update::support::Face;
use crate::server::game::blocks::set_block;
use crate::server::game::redstone::kinds::FACES;
use crate::world::rules::{Difficulty, GameRules};
use zuri_nbt::{NBTTag, encoding::LittleEndian};

const SHULKER: &str = "minecraft:shulker";
const BULLET: &str = "minecraft:shulker_bullet";
const ARROW: &str = "minecraft:arrow";
const COW: &str = "minecraft:cow";

const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
/// More health than any test takes.
const TOUGH: f32 = 10_000.0;

/// What BDS 1.26.71 answered.
#[derive(Deserialize)]
struct Recorded {
    idle: BTreeMap<String, Idle>,
    shots: Vec<Shots>,
    flights: Vec<Flights>,
    lost: Vec<Lost>,
    solids: Solids,
    blows: Blows,
    flee: Vec<Flee>,
    crowd: BTreeMap<String, Crowd>,
    pistons: Vec<Push>,
}

#[derive(Deserialize)]
struct Idle {
    openings: u32,
    shut_ticks: u32,
    open_for: BTreeMap<u32, u32>,
    opens_to: BTreeMap<i32, u32>,
}

/// Places are from the player's cell.
#[derive(Deserialize)]
struct Shots {
    shulker: [f64; 3],
    player: [f64; 3],
    then: [f64; 3],
    shots: u32,
    every: BTreeMap<u64, u32>,
    /// The tick its viewers were told that it is open, where they were.
    opens: Vec<u64>,
    /// The tick a script first read a bullet in, one after it came.
    first: Vec<u64>,
}

/// Places are from the shulker's cell, those of the paths in thousandths.
#[derive(Deserialize)]
struct Flights {
    scene: String,
    holder: [i32; 3],
    target: [i32; 3],
    player: bool,
    floor: bool,
    #[serde(default)]
    blocks: Vec<[i32; 3]>,
    paths: Vec<Vec<[f64; 3]>>,
}

#[derive(Deserialize)]
struct Lost {
    at: usize,
    path: Vec<[f64; 3]>,
}

#[derive(Deserialize)]
struct Solids {
    holds: Vec<String>,
    holds_not: Vec<String>,
    shuts_in: Vec<String>,
    turns: BTreeMap<String, u8>,
}

#[derive(Deserialize)]
struct Blows {
    damage: f32,
    /// By cause and by how far it was open: what the blow cost, and how often.
    costs: BTreeMap<String, BTreeMap<i32, BTreeMap<String, u32>>>,
}

#[derive(Deserialize)]
struct Flee {
    health: f32,
    damage: f32,
    hits: u32,
    flees: u32,
}

#[derive(Deserialize)]
struct Crowd {
    hits: u32,
    more: u32,
    moved: u32,
}

#[derive(Deserialize)]
struct Push {
    seat: String,
    way: String,
    by: String,
    /// None where it went anywhere: no two of BDS's runs were alike.
    to: Option<[i32; 3]>,
}

fn recorded() -> Recorded {
    serde_json::from_str(include_str!("../testdata/bds-1.26.71-shulkers.json"))
        .expect("the table reads")
}

/// A flat arena without natural spawning.
fn quiet(seed: u64, mode: GameMode) -> Arena {
    let mut a = arena_of(seed, Difficulty::Normal, mode, 2, |_| None);
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    a
}

fn shulker(a: &mut Arena, feet: DVec3) -> Entity {
    spawn_mob(a.world(), SHULKER, feet, 0.0, SpawnCause::Spawned)
        .unwrap_or_else(|error| panic!("{SHULKER}: {error}"))
}

/// A mob without its AI that outlives the test.
fn dummy(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let mob = a.adult(identifier, feet);
    a.world()
        .entity_mut(mob)
        .remove::<MobBrain>()
        .insert(Health::new(TOUGH));
    mob
}

/// `mob`, a dummy, opens its shell all the way for `target`.
fn open_for(a: &mut Arena, mob: Entity, target: Entity) {
    a.world().entity_mut(mob).insert(AttackTarget(target));
    a.ticks(25);
    assert_eq!(peek(a, mob), 100);
}

fn data(a: &mut Arena, mob: Entity, key: u32) -> i32 {
    a.world()
        .get::<EntityMetadata>(mob)
        .unwrap()
        .int(key)
        .unwrap()
}

fn peek(a: &mut Arena, mob: Entity) -> i32 {
    data(a, mob, ids::PEEK_ID)
}

fn face(a: &mut Arena, mob: Entity) -> u8 {
    a.world().get::<Shell>(mob).unwrap().face as u8
}

fn lost(a: &mut Arena, actor: Entity) -> f32 {
    let health = a.world().get::<Health>(actor).unwrap();
    health.max - health.current
}

fn hit(damage: f32, cause: ActorDamageCause) -> combat::Hit {
    combat::Hit {
        damage,
        cause,
        attacker: None,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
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

fn sounds(packets: &[McpePacketData]) -> Vec<String> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) => Some(sound.sound_event.to_string()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_summoned_shulkers_add_actor_matches_bds() {
    let mut a = quiet(1, GameMode::Creative);
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.71/operator/summons/shulker.bin"
    ));
    let at = &native.position;
    let feet = DVec3::new(f64::from(at.x), f64::from(at.y), f64::from(at.z));
    let mob = shulker(&mut a, feet);
    assert_eq!(a.world().get::<Velocity>(mob).unwrap().0, DVec3::ZERO);
    assert_add_actor_matches(a.world(), SHULKER, mob, &native);
}
/// `peek`, `physics`, `movement`: idle shulkers open as far, as long and as often as on
/// BDS, are heard a tick later, and nothing moves them. How often is compared within a
/// third: some 480 openings are within a seventh of it 999 times in a thousand, and half or
/// twice as many are not.
#[test]
fn an_idle_shulker_looks_around_and_stays_where_it_is() {
    let bds = &recorded().idle["floor"];
    let mut a = quiet(2, GameMode::Creative);
    let homes: Vec<DVec3> = (0..8)
        .map(|n| GROUND + DVec3::X * f64::from(3 * n - 12))
        .collect();
    let mobs: Vec<Entity> = homes.iter().map(|home| shulker(&mut a, *home)).collect();
    a.ticks(1);
    a.packets();
    let mut open: Vec<Option<u32>> = vec![None; mobs.len()];
    let (mut openings, mut shut) = (0u32, 0u32);
    let mut due = 0;
    for _ in 0..2400 {
        for mob in &mobs {
            a.world().get_mut::<Velocity>(*mob).unwrap().0 = DVec3::new(0.4, 0.4, 0.4);
        }
        a.ticks(1);
        let heard = sounds(&a.packets());
        let heard = heard.iter().filter(|name| name.starts_with("shulker."));
        assert_eq!(heard.count(), due);
        due = 0;
        for ((mob, home), open) in mobs.iter().zip(&homes).zip(&mut open) {
            assert_eq!(a.feet(*mob), *home);
            let now = peek(&mut a, *mob);
            match (*open, now) {
                (None, 0) => shut += 1,
                (None, now) => {
                    assert!(bds.opens_to.contains_key(&now), "{now}");
                    (openings, due, *open) = (openings + 1, due + 1, Some(1));
                }
                (Some(ticks), 0) => {
                    // BDS's table has a few of its own by a mark that came late.
                    let often = bds.open_for.get(&ticks).is_some_and(|times| *times > 100);
                    assert!(often, "open for {ticks} ticks");
                    (shut, due, *open) = (shut + 1, due + 1, None);
                }
                (Some(ticks), _) => *open = Some(ticks + 1),
            }
        }
    }
    let ours = f64::from(shut) / f64::from(openings);
    let theirs = f64::from(bds.shut_ticks) / f64::from(bds.openings);
    assert!((ours / theirs - 1.0).abs() < 0.33, "{ours}, BDS {theirs}");
}

/// `behavior.ranged_attack`, `behavior.nearest_attackable_target`, `shooter`, the
/// bullet's `homing`, `impact_damage` and `mob_effect`: a shulker opens for a
/// player 8 blocks away, and its bullet finds them, takes 4 health and lifts them.
#[test]
fn a_shulkers_bullet_finds_the_player_and_lifts_them() {
    let mut a = quiet(3, GameMode::Survival);
    a.move_player(GROUND + DVec3::X * 8.0);
    let player = a.player;
    let mob = shulker(&mut a, GROUND);
    let mut shot = false;
    for _ in 0..3000 {
        a.ticks(1);
        shot |= !all(&mut a, BULLET).is_empty();
        let world = a.world();
        let lifted = world
            .get::<Effects>(player)
            .is_some_and(|effects| effects.has(EffectType::LEVITATION));
        if lifted {
            assert!(shot, "lifted without a bullet");
            assert_eq!(lost(&mut a, player), 4.0);
            assert_eq!(
                a.world().get::<AttackTarget>(mob).map(|target| target.0),
                Some(player)
            );
            assert_eq!(peek(&mut a, mob), 100);
            assert_eq!(a.feet(mob), GROUND);
            return;
        }
    }
    panic!("no bullet hit in 3000 ticks (shot: {shot})");
}

/// `behavior.ranged_attack`: from every place a shulker shoots as often as on BDS, its first
/// shot comes as long after it opened (to a tick: what a client is told and what a script
/// reads tell no finer), and from 16 and 17 blocks never.
#[test]
fn a_shulker_shoots_as_often_as_on_bds() {
    let mut compared = 0;
    for bds in recorded().shots {
        let mut a = quiet(21, GameMode::Survival);
        let base = GROUND.floor();
        let away = DVec3::from(bds.shulker);
        a.move_player(base + DVec3::from(bds.player));
        let player = a.player;
        a.world().entity_mut(player).insert(Health::new(TOUGH));
        let mob = shulker(&mut a, base + away + DVec3::new(0.5, 0.0, 0.5));
        let (mut born, mut opened) = (Vec::new(), None);
        for tick in 0..400u64 {
            a.ticks(1);
            if peek(&mut a, mob) == 100 {
                opened.get_or_insert(tick);
            }
            // The first hits pushed the player back. At 15 blocks that was out of reach, and
            // there was no third shot.
            if born.len() == 1 && bds.shots > 2 {
                a.move_player(base + DVec3::from(bds.then));
            }
            // It is taken away, so that nobody is lifted.
            for bullet in all(&mut a, BULLET) {
                born.push(tick);
                a.world().despawn(bullet);
            }
        }
        if bds.shots == 0 {
            assert!(born.is_empty() && opened.is_none(), "{away}: {born:?}");
            continue;
        }
        if let ([opens], [first]) = (&bds.opens[..], &bds.first[..]) {
            let ours = born[0] - opened.expect("it opened");
            let theirs = first - 1 - opens;
            assert!(ours.abs_diff(theirs) <= 1, "{away}: {ours}, BDS {theirs}");
            compared += 1;
        }
        let usual = bds.every.iter().max_by_key(|(_, times)| **times).unwrap().0;
        assert!(born.len() >= 3, "{away}: {born:?}");
        for (n, pair) in born.windows(2).enumerate() {
            let every = pair[1] - pair[0];
            // The first wait is for the place before the push.
            let known = every == *usual || (n == 0 && bds.every.contains_key(&every));
            assert!(known, "{away}: {born:?}");
        }
    }
    assert_eq!(compared, 3);
}

/// `projectile` `homing`: every flight BDS's bullets made, at cows and at players, from the
/// floor, from walls and from ceilings, is one ours can make, to 4 thousandths of a block at
/// every tick. A course that turned where ours may not, or not where ours must, fails it.
#[test]
fn bullets_fly_as_on_bds() {
    let (mut flown, mut wrong) = (0, Vec::new());
    for (n, bds) in recorded().flights.iter().enumerate() {
        let mut a = quiet(22 + n as u64, GameMode::Survival);
        let cell = IVec3::new(0, if bds.floor { 64 } else { 100 }, 0);
        let (holder, away) = (IVec3::from(bds.holder), IVec3::from(bds.target));
        a.set_block(cell + holder, "minecraft:stone");
        a.set_block(cell + away - IVec3::Y, "minecraft:stone");
        for block in &bds.blocks {
            a.set_block(cell + IVec3::from(*block), "minecraft:stone");
        }
        let middle = DVec3::new(0.5, 0.0, 0.5);
        let shooter = dummy(&mut a, SHULKER, cell.as_dvec3() + middle);
        let face = FACES.into_iter().find(|face| face.offset() == holder);
        a.world().get_mut::<Shell>(shooter).unwrap().face = face.unwrap();
        let at = (cell + away).as_dvec3() + middle;
        let target = if bds.player {
            a.move_player(at - DVec3::X * 0.2);
            a.player
        } else {
            dummy(&mut a, COW, at)
        };
        for path in &bds.paths {
            let path: Vec<DVec3> = path
                .iter()
                .map(|place| cell.as_dvec3() + DVec3::from(*place) / 1000.0)
                .collect();
            let world = a.world();
            let bullet = spawn_mob(world, BULLET, at, 0.0, SpawnCause::Spawned).unwrap();
            let off = follow_recorded(world, [bullet, shooter, target], &path, None, 4e-3);
            if let Some(tick) = off {
                wrong.push((
                    bds.scene.clone(),
                    tick,
                    path[tick.saturating_sub(2)..=tick].to_vec(),
                ));
            }
            world.despawn(bullet);
            flown += 1;
        }
    }
    assert!(wrong.is_empty(), "{} of {flown}: {wrong:#?}", wrong.len());
    assert!(flown > 130, "{flown}");
}

/// A bullet whose target dies or goes falls as on BDS, and keeps its way.
#[test]
fn a_bullet_without_a_target_falls_as_on_bds() {
    for bds in recorded().lost {
        let mut a = quiet(40, GameMode::Creative);
        let cell = IVec3::new(0, 100, 0);
        a.set_block(cell - IVec3::Y, "minecraft:stone");
        let shooter = dummy(&mut a, SHULKER, cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5));
        let at = cell.as_dvec3() + DVec3::new(-8.5, 0.0, 0.5);
        let target = dummy(&mut a, COW, at);
        let path: Vec<DVec3> = bds
            .path
            .iter()
            .map(|place| cell.as_dvec3() + DVec3::from(*place))
            .collect();
        assert!(path.len() > bds.at + 10);
        let world = a.world();
        let bullet = spawn_mob(world, BULLET, at, 0.0, SpawnCause::Spawned).unwrap();
        let actors = [bullet, shooter, target];
        assert_eq!(
            follow_recorded(world, actors, &path, Some(bds.at), 4e-3),
            None
        );
    }
}

/// Out of the shooter's reach a player is safe, and so is one in creative.
#[test]
fn a_shulker_leaves_far_and_creative_players_alone() {
    for (mode, away) in [(GameMode::Creative, 6.0), (GameMode::Survival, 24.0)] {
        let mut a = quiet(4, mode);
        a.move_player(GROUND + DVec3::X * away);
        shulker(&mut a, GROUND);
        for _ in 0..200 {
            a.ticks(1);
            assert!(all(&mut a, BULLET).is_empty(), "{mode:?} at {away}");
        }
    }
}

/// `destroy_on_hurt`: a player's hit breaks a bullet in reach, and only there.
#[test]
fn a_player_breaks_a_bullet_in_reach() {
    for (away, breaks) in [(2.0, true), (12.0, false)] {
        let mut a = quiet(5, GameMode::Survival);
        a.move_player(GROUND);
        let player = a.player;
        let at = GROUND + DVec3::new(away, 1.0, 0.0);
        let bullet = spawn_mob(a.world(), BULLET, at, 0.0, SpawnCause::Spawned).unwrap();
        let id = a.world().get::<RuntimeId>(bullet).unwrap().0;
        a.packets();
        a.world().resource_mut::<MobActionQueue>().0.push((
            player,
            ItemUseOnActorInventoryTransaction {
                runtime_id: ActorRuntimeId {
                    actor_runtime_id: id as u64,
                },
                action_type: ActionType::Attack,
                ..Default::default()
            },
        ));
        a.ticks(1);
        assert_eq!(a.world().get_entity(bullet).is_err(), breaks, "{away}");
        a.ticks(1);
        let sent = a.packets();
        // As BDS 1.26.71 shows it, and without a sound.
        let shown = sent.iter().any(|packet| {
            matches!(packet, McpePacketData::LevelEventPacket(event)
                if (event.event_id, event.data) == (2012, 15))
        });
        assert_eq!(shown, breaks, "{away}");
        assert!(!sounds(&sent).iter().any(|name| name == "bullet.hit"));
    }
}

/// A bullet never hits the shulker that shot it, not even when it comes back to it from afar:
/// it goes through (40 of BDS's 40).
#[test]
fn a_bullet_goes_through_its_own_shooter() {
    let mut a = quiet(6, GameMode::Creative);
    let cow = dummy(&mut a, COW, GROUND + DVec3::new(-10.0, 0.0, -10.0));
    let mob = dummy(&mut a, SHULKER, GROUND);
    open_for(&mut a, mob, cow);
    for _ in 0..10 {
        shoot(a.world(), mob, cow);
        let bullet = all(&mut a, BULLET)[0];
        a.ticks(8);
        // It is over its shooter, and falls.
        a.world()
            .entity_mut(bullet)
            .insert((Position(GROUND + DVec3::Y * 1.25), Velocity(DVec3::ZERO)))
            .remove::<Homing>();
        a.ticks(20);
        assert!(
            a.world().get_entity(bullet).is_err(),
            "it reached the floor"
        );
        assert_eq!(lost(&mut a, mob), 0.0);
        assert_eq!(all(&mut a, SHULKER).len(), 1);
    }
}

/// The levitation of a bullet that broke its target finds nobody to lift.
#[test]
fn a_bullet_that_breaks_a_boat_lifts_nobody() {
    let mut a = quiet(7, GameMode::Creative);
    let mob = dummy(&mut a, SHULKER, GROUND);
    let at = GROUND + DVec3::X * 3.0;
    let boat = spawn_mob(a.world(), "minecraft:boat", at, 0.0, SpawnCause::Spawned).unwrap();
    for _ in 0..12 {
        let world = a.world();
        let bullet = spawn_mob(world, BULLET, at + DVec3::Y, 0.0, SpawnCause::Spawned).unwrap();
        world.get_mut::<ProjectileFlight>(bullet).unwrap().owner = Some(mob);
        world
            .entity_mut(bullet)
            .insert(Velocity(DVec3::NEG_Y * 0.8));
        a.ticks(3);
        if a.world().get_entity(boat).is_err() {
            return;
        }
    }
    panic!("the boat never broke");
}

/// A bullet that reaches nothing does not fly for good.
#[test]
fn a_bullet_ends_after_a_minute() {
    let mut a = quiet(18, GameMode::Creative);
    let mob = dummy(&mut a, SHULKER, GROUND);
    let cow = dummy(&mut a, COW, GROUND + DVec3::X * 20.0);
    shoot(a.world(), mob, cow);
    a.ticks(3);
    assert_eq!(all(&mut a, BULLET).len(), 1);
    a.world().resource_mut::<TickCounter>().current += 1200;
    a.ticks(1);
    assert!(all(&mut a, BULLET).is_empty());
    assert_eq!(lost(&mut a, cow), 0.0);
}

/// An arrow of nobody flies at `mob` from three blocks east.
fn arrow_at(a: &mut Arena, mob: Entity) {
    let from = a.feet(mob) + DVec3::new(3.0, 0.5, 0.0);
    let arrow = spawn_mob(a.world(), ARROW, from, 0.0, SpawnCause::Spawned).unwrap();
    a.world()
        .entity_mut(arrow)
        .insert(Velocity(DVec3::NEG_X * 2.0));
    a.ticks(4);
}

/// Tick until `mob` has been shut for ten ticks, its lid down.
fn wait_until_shut(a: &mut Arena, mob: Entity) {
    let mut shut = 0;
    for _ in 0..2000 {
        a.ticks(1);
        shut = if peek(a, mob) == 0 { shut + 1 } else { 0 };
        if shut == 10 {
            return;
        }
    }
    panic!("it never shut");
}

/// Shut, a shulker takes no arrow and little of a blow; open, all of both.
#[test]
fn a_shut_shell_turns_arrows_away_and_softens_blows() {
    let mut a = quiet(8, GameMode::Creative);
    let cow = dummy(&mut a, COW, GROUND + DVec3::new(-10.0, 0.0, -10.0));
    let mob = dummy(&mut a, SHULKER, GROUND);
    // Now and then it looks around just as the arrow comes.
    let turned_away = (0..20).any(|_| {
        wait_until_shut(&mut a, mob);
        let before = lost(&mut a, mob);
        arrow_at(&mut a, mob);
        let stayed_shut = peek(&mut a, mob) == 0;
        if stayed_shut {
            assert_eq!(lost(&mut a, mob), before);
        }
        stayed_shut
    });
    assert!(turned_away, "it was never shut for an arrow");

    let blow = hit(10.0, ActorDamageCause::EntityAttack);
    // The hurt timer of an arrow that hit runs out too.
    wait_until_shut(&mut a, mob);
    let softened = combat::hurt_mob(a.world(), mob, blow);
    assert!(softened > 0.0 && softened < 5.0, "{softened}");

    open_for(&mut a, mob, cow);
    assert_eq!(combat::hurt_mob(a.world(), mob, blow), 10.0);
    let before = lost(&mut a, mob);
    a.ticks(20);
    arrow_at(&mut a, mob);
    assert!(lost(&mut a, mob) > before);
}
/// A blow of every cause costs a shut, a peeking and an open shulker what it does on BDS.
/// (What the script's own suffocation and projectiles cost, nothing, is no blow of the
/// game's; arrows have a test of their own.)
#[test]
fn blows_cost_a_shell_what_they_do_on_bds() {
    let blows = recorded().blows;
    let mut a = quiet(23, GameMode::Creative);
    let cow = dummy(&mut a, COW, GROUND + DVec3::new(-10.0, 0.0, -10.0));
    let mut compared = 0;
    for (name, by_peek) in &blows.costs {
        let cause = match name.as_str() {
            "suffocation" | "projectile" => continue,
            "anvil" => ActorDamageCause::Anvil,
            "blockExplosion" => ActorDamageCause::BlockExplosion,
            "contact" => ActorDamageCause::Contact,
            "entityAttack" => ActorDamageCause::EntityAttack,
            "entityExplosion" => ActorDamageCause::EntityExplosion,
            "fall" => ActorDamageCause::Fall,
            "fire" => ActorDamageCause::Fire,
            "freezing" => ActorDamageCause::Freezing,
            "lava" => ActorDamageCause::Lava,
            "maceSmash" => ActorDamageCause::MaceSmash,
            "magic" => ActorDamageCause::Magic,
            "override" => ActorDamageCause::Override,
            "sonicBoom" => ActorDamageCause::SonicBoom,
            "thorns" => ActorDamageCause::Thorns,
            "void" => ActorDamageCause::Void,
            "wither" => ActorDamageCause::Wither,
            other => panic!("{other} is new"),
        };
        for (open, costs) in by_peek {
            assert_eq!(costs.len(), 1, "{name} at {open}");
            let cost: f32 = costs.keys().next().unwrap().parse().unwrap();
            let mob = dummy(&mut a, SHULKER, GROUND);
            match open {
                0 => assert!(is_shut(a.world(), mob)),
                100 => open_for(&mut a, mob, cow),
                open => {
                    let peeks = (0..3000).any(|_| {
                        a.ticks(1);
                        peek(&mut a, mob) == *open
                    });
                    assert!(peeks, "it never opened to {open}");
                }
            }
            combat::hurt_mob(a.world(), mob, hit(blows.damage, cause));
            let ours = lost(&mut a, mob);
            assert!(
                (ours - cost).abs() < 0.01,
                "{name} at {open}: {ours}, BDS {cost}"
            );
            a.world().despawn(mob);
            compared += 1;
        }
    }
    assert_eq!(compared, 48);
}

/// What holds a shulker and what shuts it in, for every block BDS was asked about that this
/// server has.
#[test]
fn the_blocks_that_hold_a_shulker_are_those_of_bds() {
    let bds = recorded().solids;
    let mut a = quiet(24, GameMode::Creative);
    let world = a.world();
    let blocks = BlockRegistry::vanilla();
    let mut unknown = Vec::new();
    let mut wrong = Vec::new();
    let names = bds.holds.iter().map(|name| (name, true));
    let asked = bds.holds.len() + bds.holds_not.len();
    for (name, held) in names.chain(bds.holds_not.iter().map(|name| (name, false))) {
        let Some(state) = blocks.default_state_id_by_name(&format!("minecraft:{name}")) else {
            unknown.push(name.as_str());
            continue;
        };
        // One was asked that holds none on its top but shuts one in.
        let shuts_in = held || bds.shuts_in.contains(name);
        if holds_at(world, state, Face::Down) != held || holds(world, state) != shuts_in {
            wrong.push(name.as_str());
        }
    }
    assert!(asked > 1200 && unknown.len() < 40, "{unknown:?}");
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// A piston holds a shulker at every side but on its top, a sticky one there too. (BDS was
/// asked about the top; that a piston holds one under it and at its west side is
/// how two shulkers of `pistons` sat before their push; the rest is taken to be alike.)
#[test]
fn only_the_top_of_a_piston_holds_no_shulker() {
    let mut a = quiet(28, GameMode::Creative);
    let world = a.world();
    let state = |name| {
        BlockRegistry::vanilla()
            .default_state_id_by_name(name)
            .unwrap()
    };
    for face in FACES {
        let top = face == Face::Down;
        assert_eq!(holds_at(world, state("minecraft:piston"), face), !top);
        assert!(holds_at(world, state("minecraft:sticky_piston"), face));
        assert!(!holds_at(world, state("minecraft:glass"), face));
    }
}

/// Which side a shulker takes that loses its block between two others.
#[test]
fn a_shulker_turns_to_the_side_it_does_on_bds() {
    let turns = recorded().solids.turns;
    assert_eq!(turns.len(), 4);
    for (sides, face_on_bds) in turns {
        let mut a = quiet(25, GameMode::Creative);
        let cell = IVec3::new(0, 70, 0);
        a.set_block(cell - IVec3::Y, "minecraft:stone");
        for side in sides.chars() {
            let way = match side {
                'N' => IVec3::NEG_Z,
                'S' => IVec3::Z,
                'W' => IVec3::NEG_X,
                _ => IVec3::X,
            };
            a.set_block(cell + way, "minecraft:stone");
        }
        let mob = shulker(&mut a, cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5));
        a.ticks(3);
        assert_eq!(face(&mut a, mob), 0, "{sides}");
        a.set_block(cell - IVec3::Y, "minecraft:air");
        a.ticks(1);
        assert_eq!(face(&mut a, mob), face_on_bds, "{sides}");
    }
}

/// Of what is before its opening only a block that would hold it drives a shulker away, and
/// of what comes into its own cell only a liquid.
#[test]
fn glass_before_its_opening_does_not_shut_a_shulker_in() {
    for (above, own, leaves) in [
        ("minecraft:glass", "minecraft:air", false),
        ("minecraft:oak_leaves", "minecraft:glass", false),
        ("minecraft:stone", "minecraft:air", true),
        ("minecraft:air", "minecraft:water", true),
    ] {
        let mut a = quiet(26, GameMode::Creative);
        let mob = shulker(&mut a, GROUND);
        a.ticks(3);
        let cell = IVec3::new(0, 64, 0);
        a.set_block(cell + IVec3::Y, above);
        a.set_block(cell, own);
        let left = (0..200).any(|_| {
            a.ticks(1);
            a.feet(mob) != GROUND
        });
        assert_eq!(left, leaves, "{above} above, {own} in its cell");
    }
}

/// `pushable_by_block` and a piston's head: each takes a shulker where it does on BDS, in the
/// cases the table has. It has none of a push up into a taken cell, of 13 in which BDS's was
/// gone before the push, nor of five in which it was somewhere else by the tick that was read:
/// from the ground up by slime, from the east wall south and north and from the south wall
/// north and up by a head.
#[test]
fn pistons_and_their_blocks_move_a_shulker_as_on_bds() {
    let (mut compared, mut wrong) = (0, Vec::new());
    for bds in recorded().pistons {
        let label = format!("{}, {} by {}", bds.seat, bds.way, bds.by);
        let (by, taken) = match bds.by.split_once(", ") {
            Some((by, _)) => (by, true),
            None => (bds.by.as_str(), false),
        };
        let (way, facing) = match bds.way.as_str() {
            "east" => (IVec3::X, 4),
            "west" => (IVec3::NEG_X, 5),
            "south" => (IVec3::Z, 2),
            "north" => (IVec3::NEG_Z, 3),
            "up" => (IVec3::Y, 1),
            _ => (IVec3::NEG_Y, 0),
        };
        let seat = match bds.seat.as_str() {
            "ground" => Face::Down,
            "ceiling" => Face::Up,
            "east wall" => Face::East,
            "west wall" => Face::West,
            _ => Face::South,
        };
        let mut a = quiet(27, GameMode::Creative);
        let cell = IVec3::new(0, 70, 0);
        let block = match by {
            "stone" => Some("minecraft:stone"),
            "slime" => Some("minecraft:slime"),
            _ => None,
        };
        let piston = cell - way * if block.is_some() { 2 } else { 1 };
        // The piston or its block may be what holds it.
        if seat.offset() != -way {
            a.set_block(cell + seat.offset(), "minecraft:obsidian");
        }
        let entry = BlockRegistry::vanilla()
            .get_by_name("minecraft:piston")
            .unwrap();
        let state = entry.with_state_value(
            entry.default_state_id,
            "facing_direction",
            StateValue::Int(facing),
        );
        set_block(a.world(), piston, state.unwrap(), false);
        if let Some(block) = block {
            a.set_block(cell - way, block);
        }
        if taken {
            a.set_block(cell + way, "minecraft:obsidian");
        }
        a.ticks(4);
        let home = cell.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
        let mob = shulker(&mut a, home);
        a.world().get_mut::<Shell>(mob).unwrap().face = seat;
        a.world().entity_mut(mob).remove::<MobBrain>();
        a.ticks(2);
        if a.feet(mob) != home {
            wrong.push(format!("{label}: it does not sit there"));
            continue;
        }
        let power = super::facets::block("minecraft:redstone_block");
        set_block(a.world(), piston - way, power, false);
        let mut to = home;
        for _ in 0..12 {
            a.ticks(1);
            to = a.feet(mob);
            if to != home {
                break;
            }
        }
        let went = (to - home).as_ivec3();
        if let Some(there) = bds.to {
            if went != IVec3::from(there) {
                wrong.push(format!("{label}: {went}, BDS {there:?}"));
            }
        } else {
            // The stone is in its cell. It is not carried along, and leaves for anywhere.
            if went != IVec3::ZERO && lost(&mut a, mob) == 0.0 {
                wrong.push(format!("{label}: carried to {went}"));
            }
            let leaves = (0..400).any(|_| {
                a.ticks(1);
                a.feet(mob) != home
            });
            if !(leaves && lost(&mut a, mob) > 0.0) {
                wrong.push(format!("{label}: it stays in the stone"));
            }
        }
        compared += 1;
    }
    assert!(
        wrong.is_empty(),
        "{} of {compared}: {wrong:#?}",
        wrong.len()
    );
    assert!(compared > 60, "{compared}");
}

/// Boats pull shulkers in. In one the shell opens for a target and shields no
/// more, as anywhere, and a shulker that teleports is out of the boat.
#[test]
fn a_shulker_in_a_boat_opens_and_teleports_out() {
    let mut a = quiet(19, GameMode::Creative);
    let cow = dummy(&mut a, COW, GROUND + DVec3::new(-10.0, 0.0, -10.0));
    let mob = dummy(&mut a, SHULKER, GROUND + DVec3::Z * 4.0);
    let world = a.world();
    let boat = spawn_mob(world, "minecraft:boat", GROUND, 0.0, SpawnCause::Spawned).unwrap();
    mount(world, mob, boat, Boarding::Placed).unwrap();
    assert!(is_shut(world, mob));

    open_for(&mut a, mob, cow);
    assert_eq!(mount_of(a.world(), mob), Some(boat));
    let blow = hit(10.0, ActorDamageCause::EntityAttack);
    assert_eq!(combat::hurt_mob(a.world(), mob, blow), 10.0);

    assert!((0..500).any(|_| teleport(a.world(), mob)));
    assert_eq!(mount_of(a.world(), mob), None);
    let feet = a.feet(mob);
    assert_eq!(feet, feet.floor() + DVec3::new(0.5, 0.0, 0.5));
}

/// `peek`, persistence of the side: a shulker whose block goes turns to another
/// that holds it, and teleports when there is none.
#[test]
fn a_shulker_whose_block_goes_turns_or_teleports() {
    let mut a = quiet(9, GameMode::Creative);
    let cell = IVec3::new(0, 65, 0);
    a.set_block(cell - IVec3::Y, "minecraft:stone");
    a.set_block(cell + IVec3::X, "minecraft:stone");
    let feet = GROUND + DVec3::Y;
    let mob = shulker(&mut a, feet);
    a.ticks(3);
    assert_eq!((a.feet(mob), face(&mut a, mob)), (feet, 0));

    a.set_block(cell - IVec3::Y, "minecraft:air");
    a.ticks(1);
    assert_eq!((a.feet(mob), face(&mut a, mob)), (feet, 5));
    a.packets();

    a.set_block(cell + IVec3::X, "minecraft:air");
    for _ in 0..200 {
        a.ticks(1);
        if a.feet(mob) != feet {
            break;
        }
    }
    let there = a.feet(mob);
    assert!(there != feet, "it hangs in the air");
    assert!((there - feet).abs().max_element() <= 8.0, "{there}");
    assert!(sounds(&a.packets()).iter().any(|name| name == "teleport"));
    // It found a place that holds it: it stays there.
    a.ticks(20);
    assert_eq!(a.feet(mob), there);
}

/// In the air with nothing within its reach to hold it a shulker stays.
#[test]
fn a_shulker_with_nothing_to_hold_it_hangs_in_the_air() {
    let mut a = quiet(10, GameMode::Creative);
    let far = DVec3::new(0.5, 200.0, 0.5);
    let mob = shulker(&mut a, far);
    a.ticks(40);
    assert_eq!(a.feet(mob), far);
}
/// A hit that leaves a shulker under half its health, in whole points, makes it teleport as
/// often as on BDS on open ground, and only to come back at once: it is heard, shut and
/// where it was. Any other hit does nothing of it. (Of 1,200 hits BDS's flee from 76, 6.3 %:
/// ours from 3.8 to 9.5 % of as many, which half and twice the chance do not give.)
#[test]
fn a_weak_shulker_flees_on_the_spot_as_often_as_on_bds() {
    let bds = recorded().flee;
    let (mut hits, mut ours, mut theirs) = (0, 0, 0);
    // The ground goes deep: none of its cells is free.
    let deep = |pos: IVec3| (pos.y < 63).then(|| super::facets::block("minecraft:stone"));
    let mut a = arena_of(11, Difficulty::Normal, GameMode::Creative, 2, deep);
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    let mob = shulker(&mut a, GROUND);
    a.ticks(1);
    for case in &bds {
        a.packets();
        let mut heard = 0;
        for _ in 0..200 {
            a.world().get_mut::<Health>(mob).unwrap().current = case.health;
            // `override` ignores the hurt timer.
            combat::hurt_mob(a.world(), mob, hit(case.damage, ActorDamageCause::Override));
            assert_eq!(a.feet(mob), GROUND);
            let flees = sounds(&a.packets()).iter().any(|name| name == "teleport");
            assert!(!flees || is_shut(a.world(), mob));
            heard += u32::from(flees);
        }
        assert_eq!(
            heard > 0,
            case.flees > 0,
            "{} - {}",
            case.health,
            case.damage
        );
        if case.flees > 0 {
            (hits, ours, theirs) = (hits + case.hits, ours + heard, theirs + case.flees);
        }
    }
    assert_eq!((hits, theirs), (1200, 76));
    assert!((46..=114).contains(&ours), "{ours} of 1200");
}

/// A bullet of `shooter` flies into the opening of `mob`'s shell.
fn bullet_into(a: &mut Arena, mob: Entity, shooter: Entity) {
    let middle = a.feet(mob) + DVec3::Y * 0.5;
    let world = a.world();
    let out = -world.get::<Shell>(mob).unwrap().face.offset().as_dvec3();
    let from = middle + out * 1.2;
    let bullet = spawn_mob(world, BULLET, from, 0.0, SpawnCause::Spawned).unwrap();
    world.get_mut::<ProjectileFlight>(bullet).unwrap().owner = Some(shooter);
    world.entity_mut(bullet).insert(Velocity(-out));
    a.ticks(2);
}
/// A shulker that flees on the spot is shown shut, also while it has a target, and only its
/// teleport is heard.
#[test]
fn viewers_see_a_shulker_shut_that_flees_on_the_spot() {
    let mut a = quiet(29, GameMode::Creative);
    let cow = dummy(&mut a, COW, GROUND + DVec3::new(-10.0, 0.0, -10.0));
    let mob = shulker(&mut a, GROUND);
    open_for(&mut a, mob, cow);
    a.world().get_mut::<Health>(mob).unwrap().current = 10.0;
    let id = a.world().get::<RuntimeId>(mob).unwrap().0;
    for _ in 0..400 {
        a.packets();
        combat::hurt_mob(a.world(), mob, hit(0.01, ActorDamageCause::Override));
        if !is_shut(a.world(), mob) {
            continue;
        }
        let mut sent = a.packets();
        a.ticks(1);
        sent.extend(a.packets());
        let heard = sounds(&sent);
        assert!(heard.iter().any(|name| name == "teleport"), "{heard:?}");
        assert!(!heard.iter().any(|name| name == "shulker.close"));
        let shown: Vec<i32> = sent
            .iter()
            .filter_map(|packet| match packet {
                McpePacketData::SetActorDataPacket(data)
                    if data.target_runtime_id.actor_runtime_id == id as u64 =>
                {
                    Some(&data.actor_data.data)
                }
                _ => None,
            })
            .flatten()
            .filter(|entry| entry.id == ids::PEEK_ID)
            .filter_map(|entry| match &entry.payload {
                DataItemEntryPayload::DataItemIntPayload(row) => Some(row.value),
                _ => None,
            })
            .collect();
        assert_eq!(shown, [0]);
        // It still has its target, and opens again.
        a.ticks(2);
        assert_eq!(peek(&mut a, mob), 100);
        return;
    }
    panic!("it never fled in 400 hits");
}

/// How often a bullet into an open shulker makes another, with `others` 2 blocks away or
/// all at one distance, against BDS.
fn copies(others: &[IVec3], hits: u32) -> u32 {
    // Between plates of stone nearly every try to teleport finds a place, as on BDS.
    let plates = |pos: IVec3| {
        (pos.y % 3 == 0 && pos.y > 63).then(|| super::facets::block("minecraft:stone"))
    };
    let mut a = arena_of(12, Difficulty::Normal, GameMode::Creative, 2, plates);
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    let home = DVec3::new(0.5, 70.0, 0.5);
    let cow = dummy(&mut a, COW, DVec3::new(-20.5, 64.0, -20.5));
    let mob = dummy(&mut a, SHULKER, home);
    let others: Vec<Entity> = others
        .iter()
        .map(|away| {
            let cell = home.floor().as_ivec3() + *away;
            // Wherever the plates are, there it sits and can open.
            a.set_block(cell - IVec3::Y, "minecraft:stone");
            a.set_block(cell, "minecraft:air");
            a.set_block(cell + IVec3::Y, "minecraft:air");
            dummy(&mut a, SHULKER, home + away.as_dvec3())
        })
        .collect();
    let (mut made, mut left) = (0, 0);
    open_for(&mut a, mob, cow);
    for _ in 0..hits {
        // It shut at the last hit, and opens again as it still has its target.
        let opens = (0..4).any(|_| {
            a.ticks(1);
            peek(&mut a, mob) == 100
        });
        assert!(opens);
        a.world().entity_mut(mob).remove::<combat::HurtTimer>();
        bullet_into(&mut a, mob, cow);
        if a.feet(mob) != home {
            // The copy found no other cell and it did.
            left += 1;
            a.world()
                .entity_mut(mob)
                .insert((Position(home), AttackTarget(cow)));
        }
        let new: Vec<Entity> = all(&mut a, SHULKER)
            .into_iter()
            .filter(|one| *one != mob && !others.contains(one))
            .collect();
        for new in new {
            assert_eq!(data(&mut a, new, ids::VARIANT), 16, "it has no colour");
            a.ticks(2);
            assert_ne!(a.feet(new), home, "it left the cell it came into");
            a.world().despawn(new);
            made += 1;
        }
    }
    assert!(left <= 2, "it is the new one that leaves: {left}");
    made
}

/// The shares of BDS's hits that made a copy, for every number of others and by how far they
/// are: within 0.25 of BDS's share in 60 hits of ours (their spread is 0.065 at the most), and
/// never where BDS never made one.
#[test]
fn bullets_multiply_open_shulkers_as_often_as_on_bds() {
    let ring = [(2, 0), (-2, 0), (0, -2), (2, -2), (-2, -2), (2, 2), (-2, 2)]
        .map(|(x, z)| IVec3::new(x, 0, z));
    let side = |d: i32| -> Vec<IVec3> {
        (-1..3)
            .flat_map(|z| [IVec3::new(d, 0, z), IVec3::new(-d, 0, z)])
            .collect()
    };
    let over = |d: i32| -> Vec<IVec3> {
        [(0, 0), (1, 0), (0, 1), (1, 1)]
            .into_iter()
            .flat_map(|(x, z)| [IVec3::new(x, d, z), IVec3::new(x, -d, z)])
            .collect()
    };
    for (kind, bds) in recorded().crowd {
        // Now and then the copy found no cell in time, and the first one did.
        assert!(kind == "ground" || bds.moved * 10 <= bds.hits, "{kind}");
        let others = match kind.split_once(' ') {
            Some(("side", away)) => side(away.parse().unwrap()),
            Some(("over", away)) => over(away.parse().unwrap()),
            Some(("above", away)) => {
                let away: i32 = away.parse().unwrap();
                [
                    (-2, -1),
                    (-2, 0),
                    (-2, 1),
                    (2, -1),
                    (2, 0),
                    (2, 1),
                    (0, -2),
                    (0, 2),
                ]
                .map(|(x, z)| IVec3::new(x, away, z))
                .to_vec()
            }
            Some(_) => panic!("{kind}"),
            // There a try to teleport finds a place one time in four (`Flee`'s test).
            None if kind == "ground" => continue,
            None => ring[..kind.parse::<usize>().unwrap()].to_vec(),
        };
        if bds.more == 0 {
            // If only one in five made a copy, 20 would show it 99 times in a hundred.
            assert_eq!(copies(&others, 20), 0, "{kind}");
            continue;
        }
        let ours = copies(&others, 60);
        let share = f64::from(bds.more) / f64::from(bds.hits);
        let own = f64::from(ours) / 60.0;
        assert!((own - share).abs() < 0.25, "{kind}: {own}, BDS {share}");
    }
}
/// `interact`, `variant`: a creative player colours a shulker with every dye, old
/// ones too, and keeps it; a survival player cannot.
#[test]
fn a_creative_player_dyes_a_shulker() {
    for mode in [GameMode::Creative, GameMode::Survival] {
        let mut a = quiet(14, mode);
        a.move_player(GROUND - DVec3::X * 2.0);
        let mob = dummy(&mut a, SHULKER, GROUND);
        assert_eq!(data(&mut a, mob, ids::VARIANT), 16);
        for (item, colour) in [
            ("black_dye", 0),
            ("red_dye", 1),
            ("green_dye", 2),
            ("brown_dye", 3),
            ("blue_dye", 4),
            ("purple_dye", 5),
            ("cyan_dye", 6),
            ("light_gray_dye", 7),
            ("gray_dye", 8),
            ("pink_dye", 9),
            ("lime_dye", 10),
            ("yellow_dye", 11),
            ("light_blue_dye", 12),
            ("magenta_dye", 13),
            ("orange_dye", 14),
            ("white_dye", 15),
            ("ink_sac", 0),
            ("cocoa_beans", 3),
            ("lapis_lazuli", 4),
            ("bone_meal", 15),
        ] {
            // A mob answers one click a tick.
            a.ticks(1);
            a.hold(&format!("minecraft:{item}"), 2);
            a.interact(mob);
            apply_pending_definitions(a.world());
            let shown = data(&mut a, mob, ids::VARIANT);
            let expected = if mode == GameMode::Creative {
                colour
            } else {
                16
            };
            assert_eq!(shown, expected, "{item} in {mode:?}");
        }
    }
}
/// The record of a shulker says nothing of its side, as BDS's: one that comes back finds it
/// again, shut and in its colour.
#[test]
fn a_shulkers_record_keeps_its_side_and_colour() {
    let mut a = quiet(15, GameMode::Creative);
    let cell = IVec3::new(0, 66, 0);
    a.set_block(cell + IVec3::NEG_Z, "minecraft:stone");
    let feet = GROUND + DVec3::Y * 2.0;
    let mob = shulker(&mut a, feet);
    let blue = {
        let world = a.world();
        world
            .get::<MobKind>(mob)
            .unwrap()
            .0
            .events
            .event("minecraft:turn_blue")
    };
    events::fire_event(a.world(), mob, &blue.unwrap(), None).unwrap();
    a.ticks(3);
    assert_eq!((a.feet(mob), face(&mut a, mob)), (feet, 2));

    let record = encode_for_tests(a.world(), mob);
    let says = |name: &[u8]| record.windows(name.len()).any(|bytes| bytes == name);
    assert!(says(b"Variant") && !says(b"Attach") && !says(b"Peek"));
    a.world().despawn(mob);
    // A record of this server's from before says it, wrongly by now, and says it no more.
    let mut fields = match NBTTag::read(&mut &record[..], LittleEndian).unwrap() {
        NBTTag::Compound(compound) => compound.0,
        other => panic!("{other:?}"),
    };
    fields.insert("AttachFace".into(), NBTTag::Byte(1u8.into()));
    let mut old = Vec::new();
    NBTTag::Compound(fields.into())
        .write(&mut old, LittleEndian)
        .unwrap();
    let mob = restore_mob(a.world(), &old).unwrap();
    let again = encode_for_tests(a.world(), mob);
    assert!(!again.windows(6).any(|bytes| bytes == b"Attach"));
    assert_eq!(data(&mut a, mob, ids::VARIANT), 4);
    a.ticks(3);
    assert_eq!((a.feet(mob), face(&mut a, mob)), (feet, 2));
}

/// `health`: 30, to the point.
#[test]
fn a_shulker_dies_of_its_authored_health() {
    let mut a = quiet(16, GameMode::Creative);
    let mob = shulker(&mut a, GROUND);
    let world = a.world();
    combat::hurt_mob(world, mob, hit(29.0, ActorDamageCause::Override));
    assert!(world.get::<Dead>(mob).is_none());
    combat::hurt_mob(world, mob, hit(1.0, ActorDamageCause::Override));
    assert!(world.get::<Dead>(mob).is_some());
}

/// `breathable`: held under water without its shell, which would take it out, it
/// loses a tick of air a tick.
#[test]
fn a_shulker_runs_out_of_air_under_water() {
    let mut a = pool(17, GameMode::Creative, false);
    let feet = DVec3::new(8.5, SURFACE + 1.0, 0.5);
    let mob = shulker(&mut a, feet);
    a.world().entity_mut(mob).remove::<(MobBrain, Shell)>();
    a.ticks(1);
    let full = a.world().get::<AirSupply>(mob).unwrap().current_ticks;
    assert_eq!(full, 300);
    a.ticks(5);
    let left = a.world().get::<AirSupply>(mob).unwrap().current_ticks;
    assert_eq!(left, full - 5);
}
