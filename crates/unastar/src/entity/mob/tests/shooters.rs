//! The blaze, the ghast and what they shoot: bursts and charges, hovering,
//! the switch to melee, and the small fireball, fireball and wither skulls.
//! No capture shows any of them acting; the timings follow the published
//! meaning of the vanilla definitions' fields (`mob::ai::ranged`).

use std::sync::Arc;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_flags;
use jolyne::valentine::types::{
    ActorRuntimeId, EnumsItemUseOnActorInventoryTransactionActionType as ActionType,
    ItemUseOnActorInventoryTransaction,
};
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, arena, arena_of, block};
use crate::ecs::TickCounter;
use crate::entity::components::{
    EffectType, Effects, GameMode, Health, OnGround, PhysicsBody, Position, Rotation, RuntimeId,
    Velocity,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::combat::fire;
use crate::entity::mob::components::{
    FloatWanderGoal, KnockbackPower, MeleeAttackGoal, NearestAttackableTargetGoal, OnHurt,
    PrioritizedTargetGoal, RandomLookAroundGoal, RandomStrollGoal, RangedAttackGoal,
    TargetNearbySensorConfig, TeleportConfig,
};
use crate::entity::mob::interaction::actions::MobActionQueue;
use crate::entity::mob::state::{AttackTarget, Dead, LastHurt};
use crate::entity::mob::*;
use crate::entity::projectile::reflect::struck_by_player;
use crate::entity::projectile::{ProjectileFlight, own};
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::collides_with_blocks;
use crate::registry::collision::Aabb;
use crate::server::game::explosion::ExplosionRandom;
use crate::world::rules::{Difficulty, GameRules};

const BLAZE: &str = "minecraft:blaze";
const GHAST: &str = "minecraft:ghast";
const COW: &str = "minecraft:cow";
const IRON_GOLEM: &str = "minecraft:iron_golem";
const ENDERMAN: &str = "minecraft:enderman";
const SKELETON: &str = "minecraft:skeleton";
const SMALL_FIREBALL: &str = "minecraft:small_fireball";
const FIREBALL: &str = "minecraft:fireball";
const WITHER_SKULLS: [&str; 2] = ["minecraft:wither_skull", "minecraft:wither_skull_dangerous"];

const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);

/// A flat arena without natural spawning whose player outlives the test.
fn quiet(seed: u64, difficulty: Difficulty, mode: GameMode) -> Arena {
    let mut a = arena_of(seed, difficulty, mode, 2, |_| None);
    let player = a.player;
    let world = a.world();
    world.resource_mut::<GameRules>().do_mob_spawning = false;
    world.insert_resource(ExplosionRandom::seeded(seed));
    world.entity_mut(player).insert(Health::new(10_000.0));
    a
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

/// A hit without knockback.
fn plain_hit(damage: f32, attacker: Option<Entity>) -> combat::Hit {
    combat::Hit {
        damage,
        cause: ActorDamageCause::EntityAttack,
        attacker,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}

fn lost(a: &mut Arena, actor: Entity) -> f32 {
    let health = a.world().get::<Health>(actor).unwrap();
    health.max - health.current
}

fn charged(a: &mut Arena, mob: Entity) -> bool {
    let flags = a.world().get::<ActorFlags>(mob).unwrap();
    flags.get(actor_flags::CHARGED).unwrap()
}

/// A projectile of `owner` at `feet` flying at `velocity`.
fn shot(a: &mut Arena, actor: &str, owner: Entity, feet: DVec3, velocity: DVec3) -> Entity {
    let world = a.world();
    let projectile = spawn_mob(world, actor, feet, 0.0, SpawnCause::Spawned)
        .unwrap_or_else(|error| panic!("{actor}: {error}"));
    world.entity_mut(projectile).insert(Velocity(velocity));
    own(world, projectile, owner);
    projectile
}

/// Tick until `projectile` is gone.
fn land(a: &mut Arena, projectile: Entity) {
    for _ in 0..60 {
        a.ticks(1);
        if a.world().get_entity(projectile).is_err() {
            return;
        }
    }
    panic!("the projectile never landed");
}

/// How many blocks named `name` are within `reach` of `around`.
fn count_blocks(a: &mut Arena, name: &str, around: IVec3, reach: i32) -> usize {
    let wanted = block(name);
    let world = a.world();
    let entry = world.registry().get_by_runtime_id(wanted).unwrap();
    let states = entry.min_state_id..=entry.max_state_id;
    let span = -reach..=reach;
    span.clone()
        .flat_map(|x| span.clone().map(move |y| (x, y)))
        .flat_map(|(x, y)| span.clone().map(move |z| IVec3::new(x, y, z)))
        .filter(|&offset| {
            world
                .block_at(around + offset)
                .is_some_and(|state| states.contains(&state))
        })
        .count()
}

/// What `watch` saw: the ticks `CHARGED` changed and the ticks a projectile
/// of the wanted kind appeared.
#[derive(Debug, Default)]
struct Seen {
    charged: Vec<(u32, bool)>,
    shots: Vec<u32>,
}

/// Tick `ticks` times, watching `mob` shoot `projectile`s.
fn watch(a: &mut Arena, mob: Entity, projectile: &str, ticks: u32) -> Seen {
    let (mut seen, mut known, mut was) = (Seen::default(), Vec::new(), charged(a, mob));
    for tick in 0..ticks {
        a.ticks(1);
        let now = charged(a, mob);
        if now != was {
            seen.charged.push((tick, now));
            was = now;
        }
        let world = a.world();
        for (entity, kind) in world.query::<(Entity, &MobKind)>().iter(world) {
            if kind.0.identifier.as_ref() == projectile && !known.contains(&entity) {
                known.push(entity);
                seen.shots.push(tick);
            }
        }
    }
    seen
}

/// How BDS 1.26.51's blaze and ghast shoot (`measured/mobs/volleys.json`).
#[derive(serde::Deserialize)]
struct Volleys {
    /// `{ticks between two shots: how often}`.
    between: std::collections::BTreeMap<u32, u32>,
    /// For how many ticks a charge showed, and how many later the shot came;
    /// read off packets, so a tick more or less each.
    shown: Vec<[u32; 2]>,
}

fn volleys(kind: &str) -> Volleys {
    let mut table: std::collections::BTreeMap<String, std::collections::BTreeMap<String, Volleys>> =
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../unastar-data/data/measured/mobs/volleys.json"
        )))
        .expect("the volleys read");
    let mut kinds = table.remove("volleys").expect("volleys");
    kinds.remove(kind).expect(kind)
}

/// `seen` has only BDS's times between two shots, each of them, and shows each
/// charge as long and as long before the shot.
fn shoots_as_on_bds(seen: &Seen, bds: &Volleys) {
    let between: Vec<u32> = seen.shots.windows(2).map(|two| two[1] - two[0]).collect();
    for gap in &between {
        assert!(bds.between.contains_key(gap), "{gap}: {seen:?}");
    }
    for gap in bds.between.keys() {
        assert!(between.contains(gap), "never {gap}: {seen:?}");
    }
    let shown: Vec<[u32; 2]> = seen
        .charged
        .windows(2)
        .filter(|two| two[0].1)
        .filter_map(|two| {
            let shot = seen.shots.iter().find(|shot| **shot > two[1].0)?;
            Some([two[1].0 - two[0].0, shot - two[1].0])
        })
        .collect();
    assert!(!shown.is_empty(), "{seen:?}");
    for one in shown {
        assert!(bds.shown.contains(&one), "shown {one:?}: {seen:?}");
    }
}

/// `behavior.ranged_attack` (`charge_shoot_trigger` 4, `burst_shots` 3,
/// `burst_interval` 0.3), `shooter`, `target_nearby_sensor`: a blaze shows
/// its charge for four seconds, shoots three small fireballs six ticks apart
/// and shows nothing for four seconds more.
#[test]
fn a_blaze_shoots_bursts_of_three_small_fireballs() {
    let mut a = quiet(1, Difficulty::Normal, GameMode::Survival);
    a.move_player(GROUND + DVec3::X * 12.0);
    let blaze = a.adult(BLAZE, GROUND);
    let seen = watch(&mut a, blaze, SMALL_FIREBALL, 480);
    let player = a.player;
    assert_eq!(
        a.world().get::<AttackTarget>(blaze).map(|t| t.0),
        Some(player)
    );
    shoots_as_on_bds(&seen, &volleys("blaze"));
    let first = seen.shots[0];
    assert_eq!(seen.shots[1..3], [first + 6, first + 12], "{seen:?}");
    // The first charge shows as soon as it has a target.
    assert!(first < 110, "{seen:?}");
}

/// `behavior.ranged_attack` (`charge_shoot_trigger` 2,
/// `charge_charged_trigger` 1): a ghast shows its charge for a second, shoots
/// one fireball and shoots again after four, facing the player.
#[test]
fn a_ghast_charges_a_fireball_every_four_seconds() {
    let mut a = quiet(2, Difficulty::Normal, GameMode::Survival);
    a.move_player(GROUND + DVec3::X * 16.0);
    let ghast = a.adult(GHAST, DVec3::new(0.5, 70.0, 0.5));
    a.world().entity_mut(ghast).remove::<FloatWanderGoal>();
    let seen = watch(&mut a, ghast, FIREBALL, 260);
    shoots_as_on_bds(&seen, &volleys("ghast"));
    // East is yaw -90.
    let yaw = a.world().get::<Rotation>(ghast).unwrap().yaw;
    assert!((yaw + 90.0).abs() < 1.0, "it faces {yaw}");
}

/// `behavior.float_wander` with `must_reach`, `navigation.float`: a ghast in
/// the open flies about and never into a block; in a room barely its size it
/// finds no point to fly to.
#[test]
fn a_ghast_only_flies_where_it_fits() {
    let stone = block("minecraft:stone");
    for walled in [false, true] {
        let mut a = arena(3, Difficulty::Normal, GameMode::Creative, move |pos| {
            let inside = (-2..=2).contains(&pos.x)
                && (64..=68).contains(&pos.y)
                && (-2..=2).contains(&pos.z);
            let shell = (-3..=3).contains(&pos.x)
                && (63..=69).contains(&pos.y)
                && (-3..=3).contains(&pos.z);
            (walled && shell && !inside).then_some(stone)
        });
        a.world().resource_mut::<GameRules>().do_mob_spawning = false;
        let start = DVec3::new(0.5, 64.2, 0.5);
        let ghast = a.adult(GHAST, start);
        let (mut kept, mut farthest) = (0, 0.0f64);
        for _ in 0..200 {
            a.ticks(1);
            let feet = a.feet(ghast);
            farthest = farthest.max(feet.distance(start));
            let world = a.world();
            let body = *world.get::<PhysicsBody>(ghast).unwrap();
            let aabb = Aabb::from_feet(feet, body.width, body.height);
            // Its own touch of a wall is no overlap.
            let inner = Aabb::new(aabb.min + 1e-6, aabb.max - 1e-6);
            assert!(!collides_with_blocks(world, inner), "in a block at {feet}");
            let brain = world.get::<MobBrain>(ghast).unwrap();
            kept += usize::from(brain.fly().point().is_some());
        }
        if walled {
            assert!(farthest < 1.5, "it left the room: {farthest}");
        } else {
            assert!(kept > 100, "only {kept} ticks with a point");
            assert!(farthest > 3.0, "it only got {farthest} away");
        }
    }
}

/// `follow_range`: a mob whose target goal authors no `within_radius` keeps
/// its target within its follow range (the blaze's 48, the ghast's, iron
/// golem's and enderman's 64, the dolphin's 48, the 1,024 of the bee and the
/// turtle; the breeze's 32 and the piglins' and the ravager's 64 once their own
/// radius is gone), one without the component within 16. (BDS
/// 1.26.51's enderman kept chasing a player 17 to 40 blocks away.)
#[test]
fn mobs_keep_their_target_within_their_follow_range() {
    for (identifier, distance, kept) in [
        (BLAZE, 40.0, true),
        (BLAZE, 52.0, false),
        (GHAST, 52.0, true),
        (IRON_GOLEM, 52.0, true),
        (ENDERMAN, 52.0, true),
        ("minecraft:bee", 52.0, true),
        ("minecraft:dolphin", 40.0, true),
        ("minecraft:turtle", 52.0, true),
        ("minecraft:breeze", 28.0, true),
        ("minecraft:breeze", 36.0, false),
        ("minecraft:piglin", 52.0, true),
        ("minecraft:piglin_brute", 52.0, true),
        ("minecraft:ravager", 52.0, true),
        (SKELETON, 24.0, false),
    ] {
        let mut a = quiet(14, Difficulty::Normal, GameMode::Creative);
        let home = DVec3::new(-15.5, SURFACE, 0.5);
        let mob = a.adult(identifier, home);
        a.world()
            .entity_mut(mob)
            .remove::<(RandomStrollGoal, TeleportConfig)>();
        // These look for targets within a radius of their own, which goes first.
        if identifier.contains("piglin")
            || ["minecraft:breeze", "minecraft:ravager"].contains(&identifier)
        {
            a.world()
                .entity_mut(mob)
                .remove::<(NearestAttackableTargetGoal, PrioritizedTargetGoal)>();
        }
        let cow = dummy(&mut a, COW, home + DVec3::X * 12.0);
        a.ticks(1);
        combat::hurt_mob(a.world(), mob, plain_hit(1.0, Some(cow)));
        a.ticks(2);
        let target = |a: &mut Arena| a.world().get::<AttackTarget>(mob).map(|t| t.0);
        assert_eq!(target(&mut a), Some(cow), "{identifier} 12 blocks away");
        let from = a.feet(mob);
        a.world().get_mut::<Position>(cow).unwrap().0 =
            DVec3::new(from.x + distance, SURFACE, from.z);
        a.ticks(5);
        assert_eq!(
            target(&mut a),
            kept.then_some(cow),
            "{identifier} {distance} blocks away"
        );
    }
}

/// The blaze's native hovering: it rises to a target far above it and, once
/// the target is lost, sinks slowly and lands unhurt.
#[test]
fn a_blaze_rises_to_its_target_and_sinks_slowly() {
    let mut a = quiet(4, Difficulty::Normal, GameMode::Survival);
    a.move_player(DVec3::new(6.5, 76.0, 0.5));
    let blaze = a.adult(BLAZE, GROUND);
    a.world().entity_mut(blaze).remove::<RandomStrollGoal>();
    a.ticks(150);
    let risen = a.feet(blaze).y;
    assert!(risen > SURFACE + 2.0, "it only rose to {risen}");

    let player = a.player;
    *a.world().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
    // Whatever is left of its rise.
    a.ticks(20);
    let (mut before, mut fastest) = (a.feet(blaze).y, 0.0f64);
    for _ in 0..400 {
        a.ticks(1);
        let now = a.feet(blaze).y;
        fastest = fastest.max(before - now);
        before = now;
    }
    assert!(
        a.world().get::<OnGround>(blaze).unwrap().0,
        "still at {before}"
    );
    assert!(fastest > 0.0 && fastest < 0.12, "fell {fastest} a tick");
    assert_eq!(lost(&mut a, blaze), 0.0);
}

/// `target_nearby_sensor`, `attack`, `behavior.melee_box_attack`, `on_hurt`:
/// a blaze stops shooting beside its target and hits it for 6, and shoots
/// again once the target is away; being hurt changes neither. (It is kept from
/// hovering, whose height is a draw: it begins a chase only from the ground.)
#[test]
fn a_blaze_hits_a_target_beside_it() {
    let mut a = quiet(5, Difficulty::Normal, GameMode::Survival);
    a.move_player(GROUND + DVec3::X * 9.0);
    let blaze = a.adult(BLAZE, GROUND);
    a.world()
        .entity_mut(blaze)
        .remove::<(RandomStrollGoal, RandomLookAroundGoal)>();
    a.world().get_mut::<MobBrain>(blaze).unwrap().never_hover();
    let attacks = |a: &mut Arena| {
        let world = a.world();
        (
            world.get::<RangedAttackGoal>(blaze).is_some(),
            world.get::<MeleeAttackGoal>(blaze).is_some(),
        )
    };
    a.ticks(30);
    assert_eq!(attacks(&mut a), (true, false), "nine blocks away");
    let player = a.player;
    let mut hit = 0.0;
    for tick in 0..100 {
        // Within its melee reach of 0.8 between the boxes.
        let beside = a.feet(blaze) + DVec3::X;
        a.move_player(beside);
        a.ticks(1);
        if tick == 5 {
            assert_eq!(attacks(&mut a), (false, true), "beside it");
            combat::player_attack(a.world(), player, blaze, &Default::default());
            a.ticks(1);
            assert_eq!(attacks(&mut a), (false, true), "beside it, hurt");
        }
        hit = lost(&mut a, player);
        if hit > 0.0 {
            break;
        }
    }
    assert_eq!(hit, 6.0);
    let away = a.feet(blaze) + DVec3::X * 9.0;
    a.move_player(away);
    a.ticks(3);
    assert_eq!(attacks(&mut a), (true, false), "away again");
}

/// `on_hurt`, `on_hurt_by_player`: a blaze that was never given its spawn
/// event gets its attacks when anything hurts it, also for no damage (BDS
/// 1.26.51 sends such hits as hurts: `tnt_water.json`); without `on_hurt`
/// only when a player does.
#[test]
fn a_hurt_blaze_gets_its_attacks() {
    for (any_hurt, by_player, damage, armed) in [
        (true, false, 1.0, true),
        (true, false, 0.0, true),
        (false, false, 1.0, false),
        (false, true, 1.0, true),
    ] {
        let mut a = quiet(15, Difficulty::Normal, GameMode::Creative);
        a.move_player(GROUND + DVec3::X * 3.0);
        let player = a.player;
        let world = a.world();
        let blaze = spawn_mob(world, BLAZE, GROUND, 0.0, SpawnCause::Event).unwrap();
        if !any_hurt {
            world.entity_mut(blaze).remove::<OnHurt>();
        }
        assert!(world.get::<TargetNearbySensorConfig>(blaze).is_none());
        if by_player {
            combat::player_attack(world, player, blaze, &Default::default());
        } else {
            combat::hurt_mob(world, blaze, plain_hit(damage, None));
        }
        a.ticks(1);
        let sensor = a.world().get::<TargetNearbySensorConfig>(blaze);
        assert_eq!(
            sensor.is_some(),
            armed,
            "on_hurt {any_hurt}, by a player {by_player}, damage {damage}"
        );
    }
}

/// `on_hit.impact_damage`, `catch_fire` of the small fireball: it hurts by 5
/// and sets what it hurt alight, but not a fire-immune blaze.
#[test]
fn a_small_fireball_hurts_by_five_and_burns() {
    for (identifier, burns) in [(COW, true), (BLAZE, false)] {
        let mut a = quiet(6, Difficulty::Normal, GameMode::Creative);
        let shooter = dummy(&mut a, BLAZE, GROUND);
        let victim = dummy(&mut a, identifier, GROUND + DVec3::X * 6.0);
        let from = GROUND + DVec3::new(2.0, 0.8, 0.0);
        let ball = shot(&mut a, SMALL_FIREBALL, shooter, from, DVec3::X * 1.3);
        land(&mut a, ball);
        assert_eq!(lost(&mut a, victim), 5.0, "{identifier}");
        let world = a.world();
        assert_eq!(fire::is_burning(world, victim), burns, "{identifier}");
        let hurt = world.get::<LastHurt>(victim).unwrap();
        assert_eq!(hurt.attacker, Some(shooter), "{identifier}");
    }
}

/// `on_hit.catch_fire` (`fire_affected_by_griefing`): a small fireball lights
/// the block it lands on, a mob's only while `mobGriefing` is on.
#[test]
fn a_small_fireball_lights_the_ground_unless_griefing_is_off() {
    for (griefing, by_player, lights) in [
        (true, false, true),
        (false, false, false),
        (false, true, true),
    ] {
        let mut a = quiet(7, Difficulty::Normal, GameMode::Creative);
        a.world().resource_mut::<GameRules>().mob_griefing = griefing;
        let blaze = dummy(&mut a, BLAZE, GROUND - DVec3::X * 8.0);
        let shooter = if by_player { a.player } else { blaze };
        let from = DVec3::new(4.5, SURFACE + 2.0, 4.5);
        let ball = shot(&mut a, SMALL_FIREBALL, shooter, from, DVec3::NEG_Y * 1.3);
        land(&mut a, ball);
        let fires = count_blocks(&mut a, "minecraft:fire", IVec3::new(4, 64, 4), 0);
        assert_eq!(
            fires == 1,
            lights,
            "griefing {griefing}, by a player {by_player}"
        );
    }
}

/// What a mob shot still follows `mobGriefing` when the mob is killed while it
/// flies, or is not there after its chunk was loaded again: a ghast's fire is lit and
/// a breeze's wind opens a trapdoor with the rule on, and neither with it off.
#[test]
fn a_shot_outlives_its_shooter_and_keeps_to_griefing() {
    use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
    use crate::registry::block::StateValue;
    let at = IVec3::new(4, 64, 4);
    let from = DVec3::new(4.5, SURFACE + 3.0, 4.5);
    for (griefing, loaded) in [(true, false), (false, false), (true, true), (false, true)] {
        let case = format!("griefing {griefing}, loaded {loaded}");
        let fly = |a: &mut Arena, mob: &str, projectile: &str| {
            let shooter = dummy(a, mob, GROUND - DVec3::X * 8.0);
            let ball = shot(a, projectile, shooter, from, DVec3::NEG_Y * 0.8);
            assert!(combat::kill_mob(a.world(), shooter));
            a.world().despawn(shooter);
            let ball = if loaded {
                let record = encode_for_tests(a.world(), ball);
                a.world().despawn(ball);
                restore_mob(a.world(), &record).unwrap()
            } else {
                ball
            };
            land(a, ball);
        };
        let mut a = quiet(7, Difficulty::Normal, GameMode::Creative);
        a.world().resource_mut::<GameRules>().mob_griefing = griefing;
        fly(&mut a, GHAST, SMALL_FIREBALL);
        let fires = count_blocks(&mut a, "minecraft:fire", at, 0);
        assert_eq!(fires == 1, griefing, "{case}: fire");

        let mut a = quiet(7, Difficulty::Normal, GameMode::Creative);
        a.world().resource_mut::<GameRules>().mob_griefing = griefing;
        a.set_block(at, "minecraft:trapdoor");
        fly(
            &mut a,
            "minecraft:breeze",
            "minecraft:breeze_wind_charge_projectile",
        );
        let world = a.world();
        let state = world.block_at(at).unwrap();
        let trapdoor = world.registry().get_by_runtime_id(state).unwrap();
        let open = trapdoor.state_value(state, "open_bit") == Some(StateValue::Byte(1));
        assert_eq!(open, griefing, "{case}: a trapdoor");
    }
}

/// A ghast's fireball that a player hit back is the player's for good: when that one is
/// gone the ghast does not get it back, and it neither breaks nor lights a block.
#[test]
fn a_returned_fireball_whose_player_is_gone_spares_the_blocks() {
    use crate::entity::components::Player;
    use crate::entity::mob::persistence::encode_for_tests;
    use crate::entity::mob::persistence::loose::SavedOwner;
    use crate::world::scoreboard::PlayerUniqueId;
    let ground = IVec3::new(4, 63, 4);
    let from = DVec3::new(4.5, SURFACE + 5.0, 4.5);
    for returned in [true, false] {
        let mut a = quiet(7, Difficulty::Normal, GameMode::Creative);
        let ghast = dummy(&mut a, GHAST, DVec3::new(-20.5, 70.0, -20.5));
        // It is saved under an id, as after an autosave.
        encode_for_tests(a.world(), ghast);
        let ball = shot(&mut a, FIREBALL, ghast, from, DVec3::NEG_Y * 0.8);
        if returned {
            let world = a.world();
            let player = world.spawn((Player, PlayerUniqueId(77))).id();
            own(world, ball, player);
            assert_eq!(world.get::<SavedOwner>(ball).unwrap().id, 77);
            world.despawn(player);
            // Somebody's arrival makes the server look for owners.
            world.spawn((Player, PlayerUniqueId(78)));
            a.ticks(1);
            let flight = a.world().get::<ProjectileFlight>(ball).unwrap();
            assert_ne!(flight.owner, Some(ghast));
        }
        land(&mut a, ball);
        let whole = a.world().block_at(ground) == Some(block("minecraft:grass_block"));
        assert_eq!(whole, returned, "returned {returned}");
        if returned {
            assert_eq!(count_blocks(&mut a, "minecraft:fire", ground, 3), 0);
        }
    }
}

/// `on_hit.definition_event`, `explode` (`causes_fire`, both `mobGriefing`
/// options): a fireball explodes where it lands, breaking and lighting blocks
/// only while `mobGriefing` is on. (Stone around the block it hits stays and
/// carries the fire: on open grass it breaks nearly all that fire could stand
/// on, and one time in five ten fireballs leave none.)
#[test]
fn a_fireball_explodes_with_fire_unless_griefing_is_off() {
    for griefing in [true, false] {
        let mut a = quiet(8, Difficulty::Normal, GameMode::Creative);
        a.world().resource_mut::<GameRules>().mob_griefing = griefing;
        let ghast = dummy(&mut a, GHAST, DVec3::new(-20.5, 70.0, -20.5));
        let mut fires = 0;
        for x in 0..10 {
            let ground = IVec3::new(-20 + 5 * x, 63, 20);
            for dx in -1..=1 {
                for dz in -1..=1 {
                    if (dx, dz) != (0, 0) {
                        a.set_block(ground + IVec3::new(dx, 0, dz), "minecraft:stone");
                    }
                }
            }
            let from = ground.as_dvec3() + DVec3::new(0.5, 3.0, 0.5);
            let ball = shot(&mut a, FIREBALL, ghast, from, DVec3::NEG_Y * 1.6);
            land(&mut a, ball);
            let broken = a.world().block_at(ground) != Some(block("minecraft:grass_block"));
            assert_eq!(broken, griefing, "at {ground}, griefing {griefing}");
            fires += count_blocks(&mut a, "minecraft:fire", ground, 2);
        }
        assert_eq!(fires > 0, griefing, "{fires} fires, griefing {griefing}");
    }
}

/// `on_hit.mob_effect`: a wither skull gives wither II for ten seconds on
/// normal, forty on hard and not at all on easy, and explodes.
#[test]
fn wither_skulls_wither_by_difficulty() {
    for skull in WITHER_SKULLS {
        for (difficulty, ticks) in [
            (Difficulty::Easy, 0u32),
            (Difficulty::Normal, 200),
            (Difficulty::Hard, 800),
        ] {
            let mut a = quiet(9, difficulty, GameMode::Creative);
            let shooter = dummy(&mut a, COW, GROUND);
            let victim = dummy(&mut a, COW, GROUND + DVec3::X * 6.0);
            let from = GROUND + DVec3::new(2.0, 0.8, 0.0);
            let ball = shot(&mut a, skull, shooter, from, DVec3::X * 1.2);
            land(&mut a, ball);
            let name = format!("{skull} on {difficulty:?}");
            assert!(lost(&mut a, victim) > 0.0, "{name}: no explosion");
            let effects = a.world().get::<Effects>(victim);
            let wither = effects.and_then(|effects| effects.get(EffectType::WITHER));
            assert_eq!(wither.is_some(), ticks > 0, "{name}");
            if let Some(wither) = wither {
                assert_eq!(wither.level, 1, "{name}");
                assert!(
                    (ticks - 2..=ticks).contains(&wither.duration_ticks),
                    "{name}: {} ticks",
                    wither.duration_ticks
                );
            }
        }
    }
}

/// `explode`: the blue skull's `max_resistance` of 4 lets it break obsidian, which
/// the black one leaves.
#[test]
fn a_blue_wither_skull_breaks_obsidian() {
    for (skull, breaks) in WITHER_SKULLS.into_iter().zip([false, true]) {
        let mut a = quiet(15, Difficulty::Normal, GameMode::Creative);
        let shooter = dummy(&mut a, COW, GROUND);
        let wall: Vec<IVec3> = (-1..=1)
            .flat_map(|z| (64..=66).map(move |y| IVec3::new(5, y, z)))
            .collect();
        for &pos in &wall {
            a.set_block(pos, "minecraft:obsidian");
        }
        let from = GROUND + DVec3::new(2.0, 1.4, 0.0);
        let ball = shot(&mut a, skull, shooter, from, DVec3::X * 1.2);
        land(&mut a, ball);
        let obsidian = Some(block("minecraft:obsidian"));
        let left = wall
            .iter()
            .filter(|pos| a.world().block_at(**pos) == obsidian)
            .count();
        assert_eq!(left < wall.len(), breaks, "{skull}: {left} left");
    }
}

/// `pushable`: a projectile that touches a mob or a player, and does not hit it, is
/// not pushed off its way. BDS 1.26.51's throws begin inside their thrower and go
/// straight (`bds-throwables.jsonl`).
#[test]
fn nobody_pushes_a_projectile() {
    for actor in [
        "minecraft:arrow",
        "minecraft:dragon_fireball",
        "minecraft:egg",
        "minecraft:ender_pearl",
        "minecraft:fireball",
        "minecraft:fireworks_rocket",
        "minecraft:lingering_potion",
        "minecraft:llama_spit",
        "minecraft:small_fireball",
        "minecraft:snowball",
        "minecraft:splash_potion",
        "minecraft:thrown_trident",
        "minecraft:wither_skull",
        "minecraft:wither_skull_dangerous",
        "minecraft:xp_bottle",
    ] {
        let mut a = quiet(16, Difficulty::Normal, GameMode::Creative);
        let shooter = dummy(&mut a, COW, GROUND);
        // Inside the cow that shot it, off its middle.
        let from = GROUND + DVec3::new(0.2, 0.5, 0.2);
        let flying = shot(&mut a, actor, shooter, from, DVec3::X * 0.05);
        for _ in 0..3 {
            a.ticks(1);
            let velocity = a.world().get::<Velocity>(flying).expect(actor).0;
            assert!(velocity.z.abs() < 1.0e-9, "{actor}: {velocity}");
            assert!((0.0..0.2).contains(&velocity.x), "{actor}: {velocity}");
        }
    }
}

/// `reflect_on_hurt`: a player's attack packet sends a fireball back where
/// the player looks. It then belongs to the player: it kills the ghast that
/// shot it, for the player's music disc and experience.
#[test]
fn a_reflected_fireball_kills_the_ghast_for_the_player() {
    let mut a = quiet(10, Difficulty::Normal, GameMode::Survival);
    let player = a.player;
    a.move_player(GROUND + DVec3::X * 2.0);
    *a.world().get_mut::<Rotation>(player).unwrap() = Rotation::new(-90.0, 0.0);
    let ghast = dummy(&mut a, GHAST, GROUND + DVec3::X * 10.0);
    a.world().get_mut::<Health>(ghast).unwrap().current = 1.0;
    let from = GROUND + DVec3::new(4.0, 1.1, 0.0);
    let ball = shot(&mut a, FIREBALL, ghast, from, DVec3::NEG_X * 1.6);
    let id = a.world().get::<RuntimeId>(ball).unwrap().0;
    a.take_drops();
    a.world().resource_mut::<MobActionQueue>().0.push((
        player,
        ItemUseOnActorInventoryTransaction {
            runtime_id: ActorRuntimeId {
                actor_runtime_id: id as u64,
            },
            action_type: ActionType::Attack,
            slot: 0,
            ..Default::default()
        },
    ));
    a.ticks(1);
    let world = a.world();
    let velocity = world.get::<Velocity>(ball).unwrap().0;
    assert!((velocity - DVec3::X * 1.6).length() < 1e-6, "{velocity}");
    let flight = world.get::<ProjectileFlight>(ball).unwrap();
    assert_eq!(flight.owner, Some(player));
    land(&mut a, ball);
    let world = a.world();
    assert!(world.get::<Dead>(ghast).is_some(), "the ghast lives");
    let hurt = world.get::<LastHurt>(ghast).unwrap();
    assert_eq!((hurt.attacker, hurt.by_player), (Some(player), true));
    let drops = a.take_drops();
    assert!(
        drops.contains(&("minecraft:music_disc_tears".to_owned(), 1)),
        "{drops:?}"
    );
    assert_eq!(
        lost(&mut a, player),
        0.0,
        "its own fireball spared the player"
    );
}

/// Hits that reflect nothing: from out of reach, by a spectator or a player
/// whose rotation is not a number, and on a projectile without
/// `reflect_on_hurt`.
#[test]
fn hits_that_may_not_reflect_leave_the_projectile_alone() {
    let near = GROUND + DVec3::new(3.0, 1.1, 0.0);
    let far = GROUND + DVec3::new(9.0, 1.1, 0.0);
    for (name, actor, at, mode, yaw, reflects) in [
        ("in reach", FIREBALL, near, GameMode::Creative, 0.0, true),
        ("too far", FIREBALL, far, GameMode::Creative, 0.0, false),
        ("spectator", FIREBALL, near, GameMode::Spectator, 0.0, false),
        ("visitor", FIREBALL, near, GameMode::Creative, 0.0, false),
        (
            "no number",
            FIREBALL,
            near,
            GameMode::Creative,
            f32::NAN,
            false,
        ),
        (
            "snowball",
            "minecraft:snowball",
            near,
            GameMode::Creative,
            0.0,
            false,
        ),
    ] {
        let mut a = quiet(11, Difficulty::Normal, mode);
        let player = a.player;
        a.move_player(GROUND);
        *a.world().get_mut::<Rotation>(player).unwrap() = Rotation::new(yaw, 0.0);
        let owner = dummy(&mut a, COW, GROUND + DVec3::Z * 12.0);
        let flying = DVec3::NEG_X * 1.6;
        let ball = shot(&mut a, actor, owner, at, flying);
        let world = a.world();
        if name == "visitor" {
            let visitor = crate::command::exec::PermissionLevel::Visitor;
            crate::server::game::client_packets::permissions::set_access(
                world,
                player,
                visitor.into(),
            );
        }
        assert_eq!(struck_by_player(world, player, ball), reflects, "{name}");
        let velocity = world.get::<Velocity>(ball).unwrap().0;
        assert_eq!(velocity != flying, reflects, "{name}: {velocity}");
        let kept = world.get::<ProjectileFlight>(ball).unwrap().owner;
        assert_eq!(kept, Some(if reflects { player } else { owner }), "{name}");
    }
}

/// A fireball that hits nothing is removed once it leaves the loaded chunks
/// or the sky; one still over them flies on. An arrow, which gravity brings
/// down, waits for its chunk however long that takes; with a loaded chunk
/// beside it, it is saved with that one (`mob::persistence::home_chunk`).
#[test]
fn a_fireball_that_misses_does_not_fly_for_ever() {
    let over = DVec3::new(0.5, 90.0, 0.5);
    let beyond = DVec3::new(500.5, 90.0, 500.5);
    let sky = DVec3::new(0.5, 390.0, 0.5);
    for (actor, feet, kept) in [
        (FIREBALL, over, true),
        (FIREBALL, beyond, false),
        (FIREBALL, sky, false),
        ("minecraft:arrow", beyond, true),
    ] {
        let mut a = quiet(12, Difficulty::Normal, GameMode::Creative);
        let cow = dummy(&mut a, COW, GROUND);
        let shot = shot(&mut a, actor, cow, feet, DVec3::X * 0.01);
        a.ticks(1);
        // Longer than anyone waits for a chunk.
        a.world().resource_mut::<TickCounter>().current += 5_000;
        a.ticks(1);
        assert_eq!(
            a.world().get_entity(shot).is_ok(),
            kept,
            "{actor} at {feet}"
        );
    }
}

/// BDS lets nobody summon a fireball, and no capture shows one: the actor
/// carries no attributes, as every projectile BDS does summon.
#[test]
fn unsummonable_projectiles_have_no_attributes() {
    let mut a = quiet(13, Difficulty::Normal, GameMode::Creative);
    let registry = a.world().resource::<MobRegistry>().clone();
    let shots = [
        SMALL_FIREBALL,
        FIREBALL,
        "minecraft:dragon_fireball",
        "minecraft:shulker_bullet",
    ];
    for identifier in shots.into_iter().chain(WITHER_SKULLS) {
        let archetype: &Arc<MobArchetype> = registry
            .get(identifier)
            .unwrap_or_else(|| panic!("{:?}", registry.unsupported_reason(identifier)));
        assert!(archetype.projectile, "{identifier}");
        assert!(archetype.attribute_seed.is_empty(), "{identifier}");
        assert!(!archetype.source.description.is_summonable, "{identifier}");
    }
}
