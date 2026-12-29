//! The wither and the breeze: their native `AddActor` (with the creaking's),
//! the wither's growing, boss bar, heads, breaking out, armour and saved
//! record, the breeze's shots, jumps and what bounces off it, and the shared
//! behaviour of the three mobs. How the wither fights is compared with BDS in
//! [`wither`](super::wither); no capture shows the other two acting, so
//! everything but the `AddActor` is checked against the vanilla definitions and
//! the rules in `mob::boss::wither`, `mob::ai::{wither, breeze}`. The creaking
//! acts in [`creaking`](super::creaking).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{
    DataItemEntryPayload, EnumsActorEvent, EnumsBossEventUpdateType as BarEvent,
};
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, arena_of, block};
use super::hostile::{assert_add_actor_matches, native};
use crate::dimension::{ActorRef, OnlinePlayers};
use crate::entity::components::{
    GameMode, Health, OnGround, PlayerSession, Position, Rotation, Velocity,
};
use crate::entity::definition::components::MovementConfig;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::boss::bar::BEAT_TICKS;
use crate::entity::mob::boss::wither::{FADING_TICKS, Growing, Wither};
use crate::entity::mob::components::{
    JumpConfig, KnockbackPower, LookAtPlayerGoal, RandomLookAroundGoal, RandomStrollGoal,
    WitherSkullsGoal,
};
use crate::entity::mob::events::is_family;
use crate::entity::mob::state::{AttackTarget, Dead, LastHurt};
use crate::entity::mob::*;
use crate::entity::projectile::ProjectileFlight;
use crate::entity::projectile::pearl::Pearl;
use crate::entity::projectile::reflect::Held;
use crate::entity::systems::BlockSource;
use crate::entity::xp_orb::XpOrb;
use crate::server::game::explosion::ExplosionRandom;
use crate::world::rules::{Difficulty, GameRules};
use crate::world::scoreboard::PlayerUniqueId;

const WITHER: &str = "minecraft:wither";
const BREEZE: &str = "minecraft:breeze";
const CREAKING: &str = "minecraft:creaking";
const COW: &str = "minecraft:cow";
const WIND_CHARGE: &str = "minecraft:breeze_wind_charge_projectile";
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);

/// A flat arena without natural spawning whose player outlives the test. Mobs
/// break no blocks unless the test turns `mobGriefing` on.
fn quiet(seed: u64, difficulty: Difficulty, mode: GameMode) -> Arena {
    let mut a = arena_of(seed, difficulty, mode, 2, |_| None);
    let player = a.player;
    let world = a.world();
    let mut rules = world.resource_mut::<GameRules>();
    rules.do_mob_spawning = false;
    rules.mob_griefing = false;
    world.insert_resource(ExplosionRandom::seeded(seed));
    world.entity_mut(player).insert(Health::new(10_000.0));
    a
}

/// Tick until `wither` is grown.
fn grow_up(a: &mut Arena, wither: Entity) {
    for _ in 0..=constants::WITHER_GROWING_TICKS {
        if a.world().get::<Growing>(wither).is_none() {
            return;
        }
        a.ticks(1);
    }
    assert!(a.world().get::<Growing>(wither).is_none(), "still growing");
}

/// A grown wither at `feet`.
fn grown(a: &mut Arena, feet: DVec3) -> Entity {
    let wither = a.adult(WITHER, feet);
    grow_up(a, wither);
    a.world()
        .entity_mut(wither)
        .insert((Position(feet), Velocity(DVec3::ZERO)));
    wither
}

/// A mob without its AI, tough enough to outlive the test.
fn dummy(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let mob = a.adult(identifier, feet);
    a.world()
        .entity_mut(mob)
        .remove::<MobBrain>()
        .insert(Health::new(10_000.0));
    mob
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

fn health(a: &mut Arena, mob: Entity) -> Health {
    a.world().get::<Health>(mob).unwrap().clone()
}

fn target(a: &mut Arena, mob: Entity) -> Option<Entity> {
    a.world().get::<AttackTarget>(mob).map(|target| target.0)
}

/// The actors of `identifier`.
fn all(a: &mut Arena, identifier: &str) -> Vec<Entity> {
    let world = a.world();
    world
        .query::<(Entity, &MobKind)>()
        .iter(world)
        .filter(|(_, kind)| kind.0.identifier.as_ref() == identifier)
        .map(|(entity, _)| entity)
        .collect()
}

fn block_name(a: &mut Arena, pos: IVec3) -> String {
    let world = a.world();
    let state = world.block_at(pos).unwrap();
    let entry = world.registry().get_by_runtime_id(state).unwrap();
    entry.string_id.clone()
}

/// What a wither's actor data says of `key`.
fn shown(a: &mut Arena, mob: Entity, key: u32) -> i64 {
    match a.world().get::<EntityMetadata>(mob).unwrap().get(key) {
        Some(DataItemEntryPayload::DataItemShortPayload(value)) => i64::from(value.value),
        Some(DataItemEntryPayload::DataItemIntPayload(value)) => i64::from(value.value),
        Some(DataItemEntryPayload::DataItemInt64Payload(value)) => value.value,
        other => panic!("{key}: {other:?}"),
    }
}

/// `health`, `movement`, `collision_box`, the flag components and the native
/// actor data of the three mobs, against the BDS summons on an easy world: the
/// wither growing, half its definition's health, half a block higher.
#[test]
fn wither_breeze_and_creaking_add_actors_match_the_native_summons() {
    let summons: [(&str, &[u8]); 3] = [
        (
            WITHER,
            include_bytes!(
                "../../../../../bds-extractor/captures/1.26.71/operator/summons/wither.bin"
            ),
        ),
        (
            BREEZE,
            include_bytes!(
                "../../../../../bds-extractor/captures/1.26.71/operator/summons/breeze.bin"
            ),
        ),
        (
            CREAKING,
            include_bytes!(
                "../../../../../bds-extractor/captures/1.26.71/operator/summons/creaking.bin"
            ),
        ),
    ];
    for (identifier, bytes) in summons {
        let native = native(bytes);
        let mut a = quiet(1, Difficulty::Easy, GameMode::Creative);
        let feet = DVec3::new(
            f64::from(native.position.x),
            f64::from(native.position.y),
            f64::from(native.position.z),
        );
        let mob = a.adult(identifier, feet);
        assert_add_actor_matches(a.world(), identifier, mob, &native);
    }
}

/// A new wither stands still, takes no damage but `/kill`'s and grows to its
/// difficulty's health in ten seconds; then it bursts, which hurts a cow beside
/// it, not the wither, and breaks blocks only with `mobGriefing`.
#[test]
fn a_new_wither_grows_beyond_harm_and_bursts() {
    for (difficulty, full, griefing) in [
        (Difficulty::Easy, 300.0, true),
        (Difficulty::Normal, 450.0, false),
        (Difficulty::Hard, 600.0, false),
    ] {
        let mut a = quiet(2, difficulty, GameMode::Creative);
        a.world().resource_mut::<GameRules>().mob_griefing = griefing;
        let wither = a.adult(WITHER, GROUND);
        let cow = dummy(&mut a, COW, GROUND + DVec3::X * 4.0);
        assert_eq!(health(&mut a, wither).current, 1.0);
        a.ticks(100);
        for cause in [ActorDamageCause::EntityAttack, ActorDamageCause::Magic] {
            let taken = combat::hurt_mob(a.world(), wither, hit(50.0, cause, None));
            assert_eq!(taken, 0.0, "{cause:?}");
        }
        let half = health(&mut a, wither).current;
        assert!((full * 0.49..full * 0.69).contains(&half), "{half}");
        assert_eq!(a.feet(wither).with_y(0.0), GROUND.with_y(0.0));
        assert_eq!(health(&mut a, cow).current, 10_000.0);

        grow_up(&mut a, wither);
        assert_eq!(health(&mut a, wither).current, full);
        assert_eq!(shown(&mut a, wither, ids::INV), 0);
        assert!(health(&mut a, cow).current < 10_000.0, "the burst");
        let floor = block_name(&mut a, IVec3::new(0, 63, 0));
        assert_eq!(floor == "minecraft:air", griefing, "{floor}");
        let taken = combat::hurt_mob(
            a.world(),
            wither,
            hit(5.0, ActorDamageCause::EntityAttack, None),
        );
        // Its armour takes six hundredths.
        assert!((taken - 4.7).abs() < 1e-4, "grown: {taken}");
    }
}

/// `boss`: a player within 55 blocks whose client has the boss is sent the bar,
/// its health as it changes, and its end as the player leaves or the boss goes.
#[test]
fn players_in_range_see_the_boss_bar() {
    let bars = |a: &mut Arena| -> Vec<(BarEvent, String, f32)> {
        a.packets()
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::BossEventPacket(bar) => {
                    Some((bar.event_type, bar.name.to_string(), bar.health_percent))
                }
                _ => None,
            })
            .collect()
    };
    let mut a = quiet(3, Difficulty::Easy, GameMode::Creative);
    let cow = a.adult(COW, GROUND + DVec3::X * 9.0);
    a.ticks(BEAT_TICKS);
    assert!(bars(&mut a).is_empty(), "a cow has none");
    a.world().despawn(cow);

    let wither = a.adult(WITHER, GROUND);
    a.ticks(1);
    let shown = bars(&mut a);
    let name = "entity.wither.name".to_owned();
    assert_eq!(shown, [(BarEvent::Add, name, 1.0 / 300.0)]);
    grow_up(&mut a, wither);
    a.ticks(BEAT_TICKS);
    let shown = bars(&mut a);
    assert!(shown.iter().all(|bar| bar.0 == BarEvent::Add));
    assert!(shown.is_sorted_by(|a, b| a.2 <= b.2), "{shown:?}");
    assert_eq!(shown.last().unwrap().2, 1.0);

    a.world().entity_mut(wither).remove::<MobBrain>();
    let feet = a.feet(wither);
    a.move_player(feet + DVec3::X * 60.0);
    a.ticks(BEAT_TICKS * 2);
    assert!(
        bars(&mut a).is_empty(),
        "out of range, and never taken away"
    );
    a.move_player(feet + DVec3::X * 50.0);
    a.ticks(BEAT_TICKS);
    assert_eq!(bars(&mut a).len(), 1);
    // Three chunks off both ways their client is not sent the wither, only 47
    // blocks away.
    let corner = DVec3::new(15.5, SURFACE, 15.5);
    for (at, seen) in [(48.5, 0), (20.5, 2)] {
        a.world().entity_mut(wither).insert(Position(corner));
        a.move_player(DVec3::new(at, SURFACE, at));
        // It is sent for one tick after it goes out of range.
        a.ticks(3);
        bars(&mut a);
        a.ticks(BEAT_TICKS * 2);
        assert_eq!(bars(&mut a).len(), seen);
    }
    a.world().despawn(wither);
    a.ticks(BEAT_TICKS * 2);
    assert!(bars(&mut a).is_empty(), "nothing takes the bar away");
}

/// `behavior.nearest_attackable_target`, `behavior.look_at_target`,
/// `behavior.wither_random_attack_pos_goal` and `can_fly`: a grown wither takes
/// a player, rises over it, shows its middle head's target and shoots.
#[test]
fn a_wither_flies_at_a_player_and_shoots_skulls() {
    let mut a = quiet(4, Difficulty::Normal, GameMode::Survival);
    let wither = grown(&mut a, GROUND);
    let player = a.player;
    let (mut skulls, mut highest) = (0, 0.0f64);
    let mut looked = false;
    let mut seen = Vec::new();
    for _ in 0..400 {
        a.ticks(1);
        for name in ["minecraft:wither_skull", "minecraft:wither_skull_dangerous"] {
            for skull in all(&mut a, name) {
                if !seen.contains(&skull) {
                    seen.push(skull);
                    let flight = a.world().get::<ProjectileFlight>(skull).unwrap();
                    assert_eq!(flight.owner, Some(wither));
                    skulls += 1;
                }
            }
        }
        highest = highest.max(a.feet(wither).y);
        let to = a.world().get::<Position>(player).unwrap().0 - a.feet(wither);
        let yaw = (-to.x).atan2(to.z).to_degrees() as f32;
        looked |= head_off(&mut a, wither, yaw) < 5.0;
    }
    assert_eq!(target(&mut a, wither), Some(player));
    assert_eq!(shown(&mut a, wither, ids::TARGET_A), 1, "the player's id");
    assert!(skulls >= 6, "{skulls} skulls in twenty seconds");
    assert!(highest > SURFACE + 3.0, "flew up to {highest}");
    assert!(looked, "never looked at its target");
    // Undead mobs are its friends: no head turns to a zombie.
    a.world().despawn(wither);
    a.world().entity_mut(player).insert(GameMode::Creative);
    dummy(&mut a, "minecraft:zombie", GROUND + DVec3::X * 6.0);
    let wither = grown(&mut a, GROUND);
    a.ticks(100);
    assert_eq!(target(&mut a, wither), None);
    assert_eq!(shown(&mut a, wither, ids::TARGET_B), -1);
}

/// `behavior.wither_target_highest_damage`: whoever hurt it most is its target,
/// and another takes over by hurting it more. `damage_sensor`: undead mobs do
/// not hurt it.
#[test]
fn a_wither_turns_on_whoever_hurt_it_most() {
    let mut a = quiet(5, Difficulty::Normal, GameMode::Creative);
    let wither = grown(&mut a, GROUND);
    let cows = [6.0, -6.0].map(|x| dummy(&mut a, COW, GROUND + DVec3::X * x));
    for (cow, damage, wanted) in [(0, 10.0, 0), (1, 30.0, 1), (0, 5.0, 1), (0, 40.0, 0)] {
        let blow = hit(damage, ActorDamageCause::EntityAttack, Some(cows[cow]));
        assert!(combat::hurt_mob(a.world(), wither, blow) > damage * 0.9);
        // Past the hurt timer.
        a.ticks(12);
        assert_eq!(target(&mut a, wither), Some(cows[wanted]), "after {damage}");
    }
    let zombie = dummy(&mut a, "minecraft:zombie", GROUND + DVec3::Z * 6.0);
    let blow = hit(10.0, ActorDamageCause::EntityAttack, Some(zombie));
    assert_eq!(combat::hurt_mob(a.world(), wither, blow), 0.0);
}

/// A hurt wither breaks the blocks around it a second later, obsidian too,
/// unbreakable ones and those that keep players from building not; `mobGriefing` stops it, and one that is not hurt breaks
/// nothing.
#[test]
fn a_hurt_wither_breaks_out_of_the_blocks_around_it() {
    let cells = [
        (IVec3::new(1, 64, 0), "minecraft:dirt"),
        (IVec3::new(-1, 66, 1), "minecraft:obsidian"),
        (IVec3::new(0, 65, 1), "minecraft:bedrock"),
        (IVec3::new(1, 65, 1), "minecraft:reinforced_deepslate"),
        (IVec3::new(-1, 65, -1), "minecraft:allow"),
        (IVec3::new(0, 65, -1), "minecraft:deny"),
        (IVec3::new(1, 65, -1), "minecraft:border_block"),
        (IVec3::new(3, 64, 0), "minecraft:stone"),
    ];
    for (griefing, hurt) in [(true, true), (false, true), (true, false)] {
        let mut a = quiet(6, Difficulty::Easy, GameMode::Creative);
        let wither = grown(&mut a, GROUND);
        a.world().entity_mut(wither).remove::<MobBrain>();
        a.world().resource_mut::<GameRules>().mob_griefing = griefing;
        for (pos, name) in cells {
            a.set_block(pos, name);
        }
        a.take_drops();
        if hurt {
            let blow = hit(5.0, ActorDamageCause::EntityAttack, None);
            combat::hurt_mob(a.world(), wither, blow);
        }
        for tick in 0..30 {
            a.world()
                .entity_mut(wither)
                .insert((Position(GROUND), Velocity(DVec3::ZERO)));
            a.ticks(1);
            if tick < 15 {
                assert_eq!(block_name(&mut a, cells[0].0), cells[0].1, "too soon");
            }
        }
        let broke = griefing && hurt;
        for (index, (pos, name)) in cells.into_iter().enumerate() {
            let left = if broke && index < 2 {
                "minecraft:air"
            } else {
                name
            };
            assert_eq!(block_name(&mut a, pos), left, "{griefing} {hurt} {name}");
        }
        let drops = a.take_drops();
        let dropped = drops.iter().any(|(item, _)| item == "minecraft:dirt");
        assert_eq!(dropped, broke, "{drops:?}");
    }
}

/// From half its health on, projectiles do not hurt it, its actor data says it
/// no longer attacks from the air, and on normal, not on easy, its guards come,
/// once. Only a hurt takes it there, and healing does not take it back.
#[test]
fn a_wither_at_half_health_is_armoured_and_calls_its_guards() {
    for (difficulty, guards) in [(Difficulty::Normal, 3), (Difficulty::Easy, 0)] {
        let mut a = quiet(7, difficulty, GameMode::Creative);
        let wither = grown(&mut a, GROUND);
        a.world().entity_mut(wither).remove::<MobBrain>();
        let arrow = hit(5.0, ActorDamageCause::Projectile, None);
        assert!(combat::hurt_mob(a.world(), wither, arrow) > 4.0);
        a.ticks(12);
        // Health that a hurt did not take changes nothing.
        let mut health = a.world().get_mut::<Health>(wither).unwrap();
        health.current = health.max / 2.0;
        a.ticks(12);
        assert_eq!(shown(&mut a, wither, ids::AERIAL_ATTACK), 1);
        let blow = hit(5.0, ActorDamageCause::EntityAttack, None);
        assert!(combat::hurt_mob(a.world(), wither, blow) > 4.0);
        a.ticks(12);
        assert_eq!(shown(&mut a, wither, ids::AERIAL_ATTACK), 0);
        assert_eq!(combat::hurt_mob(a.world(), wither, arrow), 0.0);
        // Healed again it stays armoured.
        let mut health = a.world().get_mut::<Health>(wither).unwrap();
        health.current = health.max;
        a.ticks(12);
        assert_eq!(combat::hurt_mob(a.world(), wither, arrow), 0.0);
        assert!(combat::hurt_mob(a.world(), wither, blow) > 4.0);
        a.ticks(20);
        let came = all(&mut a, "minecraft:wither_skeleton").len();
        assert_eq!(came, guards, "{difficulty:?}");
    }
}

/// A wither saved while it grows goes on growing, an armoured one stays
/// armoured, and both keep their health.
#[test]
fn a_wither_is_saved_growing_and_armoured() {
    let reload = |a: &mut Arena, wither: Entity| {
        let world = a.world();
        let record = persistence::encode_for_tests(world, wither);
        world.despawn(wither);
        persistence::restore_mob(world, &record).unwrap()
    };
    let mut a = quiet(8, Difficulty::Normal, GameMode::Creative);
    let wither = a.adult(WITHER, GROUND);
    a.ticks(51);
    let left = a.world().get::<Growing>(wither).unwrap().left;
    let before = health(&mut a, wither);
    let wither = reload(&mut a, wither);
    assert_eq!(a.world().get::<Growing>(wither).unwrap().left, left);
    let after = health(&mut a, wither);
    assert_eq!((after.current, after.max), (before.current, 450.0));
    grow_up(&mut a, wither);
    assert_eq!(health(&mut a, wither).current, 450.0);

    a.world().get_mut::<Health>(wither).unwrap().current = 100.0;
    let blow = hit(5.0, ActorDamageCause::EntityAttack, None);
    assert!(combat::hurt_mob(a.world(), wither, blow) > 4.0);
    a.ticks(1);
    let wither = reload(&mut a, wither);
    assert!(a.world().get::<Wither>(wither).unwrap().armoured);
    assert!(a.world().get::<Growing>(wither).is_none());
    let movement = a.world().get::<MovementConfig>(wither).unwrap().value;
    assert_eq!(movement, constants::WITHER_MOVEMENT);
    assert_eq!(shown(&mut a, wither, ids::AERIAL_ATTACK), 0);
    let guards = all(&mut a, "minecraft:wither_skeleton").len();
    a.ticks(5);
    let now = all(&mut a, "minecraft:wither_skeleton").len();
    assert_eq!(now, guards, "no second guard");
}

/// One saved while it crashes, or lies there, goes on with that where it is loaded: it
/// bursts once and its guards come once. How quick it shoots is kept too, also where its
/// health alone would tell otherwise.
#[test]
fn a_wither_saved_in_its_crash_goes_on_with_it() {
    let reload = |a: &mut Arena, wither: Entity| {
        let world = a.world();
        let record = persistence::encode_for_tests(world, wither);
        let state = world.get::<Wither>(wither).unwrap().clone();
        world.despawn(wither);
        let wither = persistence::restore_mob(world, &record).unwrap();
        let loaded = world.get::<Wither>(wither).unwrap();
        assert_eq!(
            (loaded.falling, loaded.down_for(), loaded.gap),
            (state.falling, state.down_for(), state.gap)
        );
        (wither, state)
    };
    let mut a = quiet(22, Difficulty::Normal, GameMode::Creative);
    let wither = grown(&mut a, GROUND);
    let blow = || hit(5.0, ActorDamageCause::EntityAttack, None);
    a.world().get_mut::<Health>(wither).unwrap().current = 375.0;
    combat::hurt_mob(a.world(), wither, blow());
    let (wither, state) = reload(&mut a, wither);
    assert_eq!(state.gap, constants::WITHER_SKULL_GAP / 2);

    a.world()
        .entity_mut(wither)
        .insert(Position(GROUND + DVec3::Y * 12.0));
    a.world().get_mut::<Health>(wither).unwrap().current = 100.0;
    combat::hurt_mob(a.world(), wither, blow());
    let (wither, state) = reload(&mut a, wither);
    assert!(state.falling);
    assert_eq!(state.gap, constants::WITHER_SKULL_GAP);
    let guards = |a: &mut Arena| all(a, "minecraft:wither_skeleton").len();
    assert_eq!(guards(&mut a), 0);
    a.ticks(20);
    assert_eq!(guards(&mut a), 3);

    let (wither, state) = reload(&mut a, wither);
    assert!(!state.falling && state.lies());
    a.ticks(5);
    let lies = a.world().get::<Wither>(wither).unwrap().down_for();
    // It does nothing in the tick it is loaded in.
    assert_eq!(lies + 4, state.down_for());
    assert_eq!(guards(&mut a), 3, "no second guards");
}

/// A killed wither fades as the ones of BDS did: its counter, its two looks, its three
/// sounds, its last burst with the second death, and then its star and its experience,
/// once. Saved and loaded on the way it goes on where it was.
#[test]
fn a_wither_fades_as_on_bds() {
    let bds: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-wither-death.json")).unwrap();
    let number = |value: &serde_json::Value| value.as_i64().unwrap();
    let ends = number(&bds["ends"]);
    let flickers: Vec<i64> = bds["flickers"]
        .as_array()
        .unwrap()
        .iter()
        .map(number)
        .collect();
    let sounds: Vec<(i64, String)> = bds["sounds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (number(&row[0]), row[1].as_str().unwrap().to_owned()))
        .collect();
    for reloaded in [None, Some(100)] {
        let mut a = quiet(17, Difficulty::Easy, GameMode::Creative);
        a.move_player(GROUND + DVec3::X * 30.0);
        a.world().resource_mut::<GameRules>().mob_griefing = true;
        let mut wither = a.adult(WITHER, GROUND);
        a.ticks(2);
        let feet = a.feet(wither);
        combat::hurt_mob(
            a.world(),
            wither,
            hit(10_000.0, ActorDamageCause::Override, None),
        );
        assert!(a.world().get::<Dead>(wither).is_some());
        // The tick it dies in.
        a.ticks(1);
        let deaths = |packets: &[McpePacketData]| {
            let deaths = packets.iter().filter(|packet| {
                matches!(packet, McpePacketData::ActorEventPacket(event)
                    if event.event_id == EnumsActorEvent::Death)
            });
            deaths.count()
        };
        assert_eq!(deaths(&a.packets()), 1);
        let (mut heard, mut looks) = (Vec::new(), Vec::new());
        let mut look = shown(&mut a, wither, ids::AERIAL_ATTACK);
        assert_eq!(look, 1);
        for tick in 1..=ends {
            if reloaded == Some(tick) {
                let world = a.world();
                let record = persistence::encode_for_tests(world, wither);
                world.despawn(wither);
                wither = persistence::restore_mob(world, &record).unwrap();
                assert!(world.get::<Dead>(wither).is_some());
                // Its look is not saved.
                look = shown(&mut a, wither, ids::AERIAL_ATTACK);
                a.packets();
            }
            assert_eq!(all(&mut a, WITHER), [wither], "tick {tick}");
            assert_eq!(stars(&mut a), 0, "tick {tick}");
            a.ticks(1);
            assert_eq!(shown(&mut a, wither, ids::INV), 199 - tick, "tick {tick}");
            let now = shown(&mut a, wither, ids::AERIAL_ATTACK);
            if now != look {
                looks.push(tick);
                look = now;
            }
            let packets = a.packets();
            assert_eq!(deaths(&packets), usize::from(tick == ends), "tick {tick}");
            for packet in packets {
                match packet {
                    McpePacketData::LevelSoundEventPacket(sound)
                        if sound.sound_event.starts_with("death") =>
                    {
                        let up = f64::from(sound.position.y) - feet.y;
                        assert!((up - bds["eyes"].as_f64().unwrap()).abs() < 1e-3, "{up}");
                        heard.push((tick, sound.sound_event.to_string()));
                    }
                    McpePacketData::LevelEventPacket(event) if event.event_id == 2025 => {
                        let up = f64::from(event.position.y) - feet.y;
                        assert_eq!(tick, ends);
                        assert!((up - bds["blast"]["up"].as_f64().unwrap()).abs() < 1e-3);
                        assert_eq!(i64::from(event.data), number(&bds["blast"]["size"]));
                    }
                    _ => {}
                }
            }
        }
        assert_eq!(heard, sounds);
        if reloaded.is_none() {
            assert_eq!(looks, flickers);
        }
        let below = (feet - DVec3::Y * 0.5).floor().as_ivec3();
        assert_eq!(block_name(&mut a, below), "minecraft:air", "it blew up");
        assert_eq!(stars(&mut a), 1);
        assert_eq!(experience(&mut a), 0);
        a.ticks(1);
        assert!(all(&mut a, WITHER).is_empty());
        assert_eq!((stars(&mut a), experience(&mut a)), (1, 50));
    }
}

fn stars(a: &mut Arena) -> u32 {
    let world = a.world();
    let mut items = world.query::<&crate::entity::components::ItemEntityStack>();
    let stars = items
        .iter(world)
        .filter(|stack| stack.0.item_id() == "minecraft:nether_star");
    stars.map(|stack| u32::from(stack.0.count)).sum()
}

fn experience(a: &mut Arena) -> u32 {
    let world = a.world();
    world
        .query::<&XpOrb>()
        .iter(world)
        .map(|orb| orb.value)
        .sum()
}

/// `behavior.fire_at_target`: a breeze shoots its wind charges at a player in
/// range, 30 ticks and more between two, and they strike.
#[test]
fn a_breeze_shoots_wind_charges_at_a_player() {
    let mut a = quiet(9, Difficulty::Normal, GameMode::Survival);
    a.move_player(GROUND + DVec3::X * 7.0);
    let breeze = a.adult(BREEZE, GROUND);
    let (mut seen, mut shots) = (Vec::new(), Vec::new());
    for tick in 0..400u32 {
        a.ticks(1);
        for charge in all(&mut a, WIND_CHARGE) {
            if !seen.contains(&charge) {
                seen.push(charge);
                shots.push(tick);
                let flight = a.world().get::<ProjectileFlight>(charge).unwrap();
                assert_eq!(flight.owner, Some(breeze));
            }
        }
    }
    let player = a.player;
    assert_eq!(target(&mut a, breeze), Some(player));
    assert!(shots.len() >= 3, "shots at {shots:?}");
    assert!(
        shots.windows(2).all(|pair| pair[1] - pair[0] >= 30),
        "{shots:?}"
    );
    assert!(health(&mut a, player).current < 10_000.0, "none struck");
}

/// `behavior.jump_around_target` and the breeze's native landing: it leaps
/// high, with `JUMP_GOAL_JUMP` raised while it flies, and is not hurt when it
/// lands. `behavior.move_around_target`: one far off comes nearer.
#[test]
fn a_breeze_leaps_around_a_player() {
    let mut a = quiet(10, Difficulty::Normal, GameMode::Survival);
    a.move_player(GROUND + DVec3::X * 7.0);
    let breeze = a.adult(BREEZE, GROUND);
    let (mut leaps, mut highest, mut flying) = (0, 0.0f64, false);
    for _ in 0..600 {
        a.ticks(1);
        let world = a.world();
        let flags = world.get::<ActorFlags>(breeze).unwrap();
        let now = flags.get(actor_flags::JUMP_GOAL_JUMP).unwrap();
        leaps += u32::from(now && !flying);
        flying = now;
        highest = highest.max(a.feet(breeze).y);
    }
    assert!(leaps >= 2, "{leaps} leaps in thirty seconds");
    assert!(highest > SURFACE + 1.5, "leapt up to {highest}");
    let hurt = a.world().get::<LastHurt>(breeze).map(|hurt| hurt.cause);
    assert_eq!(hurt, None, "a landing hurt it");

    let mut a = quiet(11, Difficulty::Normal, GameMode::Survival);
    let far = GROUND + DVec3::X * 22.0;
    a.move_player(far);
    let breeze = a.adult(BREEZE, GROUND);
    let came = (0..400).any(|_| {
        a.ticks(1);
        a.feet(breeze).distance(far) < 9.0
    });
    assert!(came, "stayed at {}", a.feet(breeze));
}

/// `reflect_projectiles` and `damage_sensor`: an arrow bounces off a breeze at
/// half its speed, still its shooter's, and hurts it no more than any other
/// projectile does; a wind charge does hurt it. As on BDS 1.26.71 the arrow stays where
/// it met the breeze while that is there, and flies on once it is away.
#[test]
fn arrows_bounce_off_a_breeze_and_wind_charges_hurt_it() {
    let mut a = quiet(12, Difficulty::Normal, GameMode::Creative);
    let breeze = dummy(&mut a, BREEZE, GROUND);
    let cow = dummy(&mut a, COW, GROUND + DVec3::new(9.0, 0.0, 6.0));
    let shoot = |a: &mut Arena, name: &str| {
        let world = a.world();
        let from = GROUND + DVec3::new(4.0, 1.0, 0.0);
        let shot = spawn_mob(world, name, from, 0.0, SpawnCause::Spawned)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        world.entity_mut(shot).insert(Velocity(DVec3::NEG_X * 1.6));
        world.get_mut::<ProjectileFlight>(shot).unwrap().owner = Some(cow);
        shot
    };
    let arrow = shoot(&mut a, "minecraft:arrow");
    let bounced = (0..10).any(|_| {
        a.ticks(1);
        let flight = *a.world().get::<ProjectileFlight>(arrow).unwrap();
        assert_eq!(flight.owner, Some(cow));
        a.world().get::<Held>(arrow).is_some()
    });
    assert!(bounced, "the arrow flew on");
    let velocity = a.world().get::<Velocity>(arrow).unwrap().0;
    assert!((0.6..0.95).contains(&velocity.x), "{velocity}");
    let met = a.feet(arrow);
    a.ticks(5);
    assert_eq!(a.feet(arrow), met, "it is held");
    let aged = a.world().get::<Velocity>(arrow).unwrap().0;
    assert!(aged.y < velocity.y - 0.2 && aged.x < velocity.x, "{aged}");
    let stood = a.feet(breeze);
    a.world().get_mut::<Position>(breeze).unwrap().0 = stood - DVec3::X * 6.0;
    a.ticks(2);
    assert!(a.feet(arrow).x > met.x + 0.5, "{}", a.feet(arrow));
    a.world().get_mut::<Position>(breeze).unwrap().0 = stood;
    assert_eq!(health(&mut a, breeze).current, 10_000.0);
    let blow = hit(5.0, ActorDamageCause::Projectile, Some(cow));
    assert_eq!(combat::hurt_mob(a.world(), breeze, blow), 0.0);

    a.world().despawn(arrow);
    let charge = shoot(&mut a, "minecraft:wind_charge_projectile");
    for _ in 0..10 {
        a.ticks(1);
    }
    assert!(a.world().get_entity(charge).is_err(), "it burst");
    assert_eq!(health(&mut a, breeze).current, 9_999.0);
}

/// A projectile that bounced off a breeze stays its shooter's: a pearl takes its
/// thrower to where it lands once the breeze let go of it.
#[test]
fn a_bounced_projectile_is_still_its_shooters() {
    let mut a = quiet(13, Difficulty::Normal, GameMode::Creative);
    let breeze = dummy(&mut a, BREEZE, GROUND);
    let player = a.player;
    let world = a.world();
    let from = GROUND + DVec3::new(4.0, 1.0, 0.0);
    let pearl = "minecraft:ender_pearl";
    let pearl = spawn_mob(world, pearl, from, 0.0, SpawnCause::Spawned).unwrap();
    world.entity_mut(pearl).insert(Velocity(DVec3::NEG_X * 1.6));
    world.get_mut::<ProjectileFlight>(pearl).unwrap().owner = Some(player);
    // A pearl knows its thrower by unique id, among those online.
    let thrower = PlayerUniqueId(4711);
    world.entity_mut(pearl).insert(Pearl::thrown_by(thrower));
    let actor = ActorRef::of(world, player);
    let session = world.get::<PlayerSession>(player).unwrap().session_id;
    world
        .resource_mut::<OnlinePlayers>()
        .insert(session, thrower, actor);
    let mut bounced = false;
    let landed = (0..100).any(|_| {
        a.ticks(1);
        if a.world().get::<Held>(pearl).is_some() && !bounced {
            bounced = true;
            let away = a.feet(breeze) - DVec3::X * 6.0;
            a.world().get_mut::<Position>(breeze).unwrap().0 = away;
        }
        a.world().get::<ProjectileFlight>(pearl).is_none()
    });
    assert!(bounced && landed, "bounced {bounced}, landed {landed}");
    let feet = a.feet(player) - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT;
    // They stood 17 blocks away.
    assert!(feet.distance(GROUND) < 12.0 && feet.x > 1.0, "{feet}");
}

/// A projectile that bounced off a breeze flies through its shooter, who stands in its way
/// back, and hurts another who stands there.
#[test]
fn a_bounced_arrow_spares_its_shooter() {
    for own in [true, false] {
        let mut a = quiet(14, Difficulty::Normal, GameMode::Creative);
        let breeze = dummy(&mut a, BREEZE, GROUND);
        let in_the_way = dummy(&mut a, COW, GROUND + DVec3::X * 1.95);
        let elsewhere = dummy(&mut a, COW, GROUND + DVec3::new(9.0, 0.0, 6.0));
        let world = a.world();
        let from = GROUND + DVec3::new(1.1, 1.0, 0.0);
        let arrow = "minecraft:arrow";
        let arrow = spawn_mob(world, arrow, from, 0.0, SpawnCause::Spawned).unwrap();
        world.entity_mut(arrow).insert(Velocity(DVec3::NEG_X * 1.6));
        let shooter = if own { in_the_way } else { elsewhere };
        world.get_mut::<ProjectileFlight>(arrow).unwrap().owner = Some(shooter);
        a.ticks(1);
        assert!(a.world().get::<Held>(arrow).is_some(), "it met the breeze");
        let away = a.feet(breeze) - DVec3::X * 6.0;
        a.world().get_mut::<Position>(breeze).unwrap().0 = away;
        let beyond = a.feet(in_the_way).x + 0.5;
        let passed = (0..6).any(|_| {
            a.ticks(1);
            a.world()
                .get::<Position>(arrow)
                .is_some_and(|at| at.0.x > beyond)
        });
        assert_eq!(passed, own);
        let unhurt = health(&mut a, in_the_way).current == 10_000.0;
        assert_eq!(unhurt, own, "the shooter's own: {own}");
    }
}

fn head_off(a: &mut Arena, mob: Entity, yaw: f32) -> f32 {
    let rotation = *a.world().get::<Rotation>(mob).unwrap();
    ((rotation.head_yaw - yaw + 540.0).rem_euclid(360.0) - 180.0).abs()
}

/// `physics`: dropped from two and a half blocks up, which hurts none (a
/// creaking has one health), each lands on the floor and stays.
/// `behavior.random_stroll`, `navigation.walk`, `movement`: left alone it walks
/// somewhere.
#[test]
fn bosses_and_the_creaking_land_and_stroll() {
    for identifier in [WITHER, BREEZE, CREAKING] {
        let mut a = quiet(20, Difficulty::Normal, GameMode::Creative);
        let mob = a.adult(identifier, GROUND + DVec3::Y * 2.5);
        a.world()
            .entity_mut(mob)
            .remove::<(RandomStrollGoal, RandomLookAroundGoal)>();
        a.ticks(100);
        assert_eq!(a.feet(mob).y, SURFACE, "{identifier}");
        assert!(a.world().get::<OnGround>(mob).unwrap().0, "{identifier}");
        a.world().despawn(mob);

        let mob = a.adult(identifier, GROUND);
        let strolled = (0..6000).any(|_| {
            a.ticks(1);
            a.feet(mob).distance(GROUND) > 1.0
        });
        assert!(strolled, "{identifier} never strolled");
    }
}

/// `jump.static`: a strolling wither jumps at a block in its way, but without a
/// target it loses so much of its rise that a block holds it, at a step and in a
/// pit one deep. With a higher jump it gets up both. A stroll prefers grass: only
/// what it has to climb is grass.
#[test]
fn a_wither_without_a_target_jumps_and_gets_up_no_block() {
    for (scene, low) in [("step", SURFACE), ("pit", SURFACE - 1.0)] {
        for (power, climbs) in [(None, false), (Some(1.2), true)] {
            let build = |pos: IVec3| match scene {
                "step" => match (pos.x >= 3, pos.y) {
                    (true, 64) => Some(block("minecraft:grass_block")),
                    (false, 63) => Some(block("minecraft:stone")),
                    _ => None,
                },
                _ if pos.x.abs() > 3 || pos.z.abs() > 3 => None,
                _ => match pos.y {
                    62 => Some(block("minecraft:stone")),
                    63 => Some(block("minecraft:air")),
                    _ => None,
                },
            };
            let mut a = arena_of(21, Difficulty::Normal, GameMode::Creative, 2, build);
            let mut rules = a.world().resource_mut::<GameRules>();
            rules.do_mob_spawning = false;
            rules.mob_griefing = false;
            let wither = grown(&mut a, DVec3::new(0.5, low, 0.5));
            let mut mob = a.world().entity_mut(wither);
            // The bursts of its skulls would throw it up.
            mob.remove::<WitherSkullsGoal>();
            if let Some(jump_power) = power {
                mob.insert(JumpConfig { jump_power });
            }
            let mut rise = 0.0_f64;
            let up = (0..6000).any(|_| {
                a.ticks(1);
                let height = a.feet(wither).y - low;
                rise = rise.max(height);
                height >= 1.0 && a.world().get::<OnGround>(wither).unwrap().0
            });
            assert_eq!(up, climbs, "{scene}, jump {power:?}: rose {rise}");
            if !climbs {
                assert!((0.3..1.0).contains(&rise), "{scene}: rose {rise}");
            }
        }
    }
}

/// `behavior.look_at_player` turns the head to a player four blocks away and
/// `behavior.random_look_around` turns it by itself.
#[test]
fn the_wither_and_the_breeze_look_at_players_and_around() {
    for identifier in [WITHER, BREEZE] {
        let mut a = quiet(21, Difficulty::Normal, GameMode::Creative);
        let settled = |a: &mut Arena| {
            let mob = a.adult(identifier, GROUND);
            if identifier == WITHER {
                grow_up(a, mob);
            }
            a.world().entity_mut(mob).remove::<RandomStrollGoal>();
            mob
        };
        let mob = settled(&mut a);
        a.world().entity_mut(mob).remove::<RandomLookAroundGoal>();
        a.move_player(GROUND + DVec3::X * 4.0);
        let looked = (0..3000).any(|_| {
            a.ticks(1);
            head_off(&mut a, mob, -90.0) < 1.0
        });
        assert!(looked, "{identifier} never looked at the player");
        a.world().despawn(mob);

        let mob = settled(&mut a);
        a.world().entity_mut(mob).remove::<LookAtPlayerGoal>();
        let looked = (0..3000).any(|_| {
            a.ticks(1);
            head_off(&mut a, mob, 0.0) > 5.0
        });
        assert!(looked, "{identifier} never looked around");
    }
}

/// `behavior.float`: each rises from the floor of a pool.
#[test]
fn bosses_and_the_creaking_float() {
    let water = block("minecraft:water");
    for (identifier, ticks) in [(WITHER, 800), (BREEZE, 200), (CREAKING, 200)] {
        let mut a = arena_of(22, Difficulty::Normal, GameMode::Creative, 1, |pos| {
            (64..=71).contains(&pos.y).then_some(water)
        });
        let mob = a.adult(identifier, GROUND);
        a.world().entity_mut(mob).remove::<RandomStrollGoal>();
        let rose = (0..ticks).any(|_| {
            a.ticks(1);
            a.feet(mob).y > SURFACE + 3.0
        });
        assert!(rose, "{identifier} sunk at {}", a.feet(mob));
    }
}

/// `type_family`; `pushable_by_entity`: two in one spot push each other apart;
/// `persistent` keeps the wither and the breeze where no player is near, and the
/// creaking goes by its `despawn`.
#[test]
fn bosses_and_the_creaking_push_apart_and_stay_or_despawn() {
    let families: [(&str, &[&str], &str, bool); 3] = [
        (
            WITHER,
            &["wither", "skeleton", "monster", "undead", "mob"],
            "animal",
            true,
        ),
        (BREEZE, &["breeze", "monster", "mob"], "undead", true),
        (CREAKING, &["creaking", "monster", "mob"], "undead", false),
    ];
    for (identifier, of, not, stays) in families {
        let mut a = quiet(23, Difficulty::Normal, GameMode::Creative);
        let pair = [0.0, 0.2].map(|x| {
            let mob = a.adult(identifier, GROUND + DVec3::X * x);
            a.world().entity_mut(mob).remove::<RandomStrollGoal>();
            mob
        });
        for family in of {
            assert!(
                is_family(a.world(), pair[0], family),
                "{identifier} {family}"
            );
        }
        assert!(!is_family(a.world(), pair[0], not), "{identifier} {not}");
        a.ticks(40);
        let apart = a.feet(pair[0]).distance(a.feet(pair[1]));
        assert!(apart > 0.3, "{identifier}: {apart} apart");
        a.move_player(DVec3::new(200.5, SURFACE, 0.5));
        a.ticks(5);
        for mob in pair {
            assert_eq!(a.world().get_entity(mob).is_ok(), stays, "{identifier}");
        }
    }
}

/// `loot`, `experience_reward` and `health`: killed by a player, the wither
/// leaves its star and 50 experience, the breeze one or two rods and 10, the
/// creaking nothing.
#[test]
fn bosses_and_the_creaking_leave_their_loot_and_experience() {
    for (identifier, item, counts, experience) in [
        (WITHER, "minecraft:nether_star", 1..=1, 50),
        (BREEZE, "minecraft:breeze_rod", 1..=2, 10),
        (CREAKING, "", 0..=0, 0),
    ] {
        let mut a = quiet(24, Difficulty::Normal, GameMode::Survival);
        let mob = a.adult(identifier, GROUND);
        if identifier == WITHER {
            grow_up(&mut a, mob);
        }
        let feet = a.feet(mob);
        a.move_player(feet - DVec3::X * 2.0);
        a.take_drops();
        let player = a.player;
        let world = a.world();
        world.get_mut::<Health>(mob).unwrap().current = 0.1;
        combat::player_attack(world, player, mob, &Default::default());
        assert!(world.get::<Dead>(mob).is_some(), "{identifier}");
        // Out of the reach of the orbs and of the wither's last burst.
        a.move_player(feet + DVec3::X * 20.0);
        if identifier == WITHER {
            // The tick it dies in, and those it fades for.
            a.ticks(1 + u64::from(FADING_TICKS));
        }
        let drops = a.take_drops();
        assert!(drops.iter().all(|(name, _)| name == item), "{drops:?}");
        let count: u32 = drops.iter().map(|(_, count)| count).sum();
        assert!(counts.contains(&count), "{identifier}: {drops:?}");
        a.ticks(21);
        let world = a.world();
        let orbs: u32 = world.query::<&XpOrb>().iter(world).map(|o| o.value).sum();
        assert_eq!(orbs, experience, "{identifier}");
    }
}

/// `hurt_on_condition`: lava kills a breeze and a creaking; `fire_immune` and no
/// such condition: not a wither.
#[test]
fn lava_kills_the_breeze_and_the_creaking_but_not_the_wither() {
    for (identifier, dies) in [(WITHER, false), (BREEZE, true), (CREAKING, true)] {
        let mut a = quiet(25, Difficulty::Normal, GameMode::Creative);
        let mob = a.adult(identifier, GROUND);
        if identifier == WITHER {
            grow_up(&mut a, mob);
        }
        a.world().entity_mut(mob).remove::<MobBrain>();
        for x in -1..=1 {
            for z in -1..=1 {
                a.set_block(IVec3::new(x, 64, z), "minecraft:lava");
            }
        }
        a.world().get_mut::<Position>(mob).unwrap().0 = GROUND;
        let died = (0..200).any(|_| {
            a.ticks(1);
            a.world().get_entity(mob).is_err() || a.world().get::<Dead>(mob).is_some()
        });
        assert_eq!(died, dies, "{identifier}");
    }
}
