//! The vindicator (its axe, its anger, "Johnny", the doors it breaks for a
//! raid) and the pillager (its crossbow, its fists under water).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_rules::ids::Enchantment;

use super::drowned::summon;
use super::facets::{Arena, arena, block, floor};
use super::pets::wait;
use super::raiders::{
    EVOKER, GROUND, PILLAGER, VINDICATOR, data, freeze, health, held, hit, plain_weapon, still,
    target, tough_player, without,
};
use super::villager::fire;
use crate::command::{CommandSource, execute};
use crate::entity::components::{ArmourInventory, GameMode, Health, Rotation, Velocity};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::combat;
use crate::entity::mob::components::doors::BreakDoorConfig;
use crate::entity::mob::components::{
    DamageSensorConfig, DealsDamageRule, FloatGoal, MeleeAttackGoal, NearestAttackableTargetGoal,
    OnHurt, OnHurtByPlayer, RangedAttackGoal, SelfEvent, SensorTrigger, TargetNearbySensorConfig,
    TargetTrigger,
};
use crate::entity::mob::gear::spawn::table_slot;
use crate::entity::mob::gear::{GearSlot, MobEquipment, mainhand};
use crate::entity::mob::interaction::naming::name_mob;
use crate::entity::mob::state::{Dead, LastHurt};
use crate::entity::mob::{MobKind, SpawnCause, constants::TICKS_PER_SECOND, spawn_mob};
use crate::entity::player_life::hurt_player;
use crate::entity::projectile::enchanted::ArrowEnchants;
use crate::entity::projectile::{ProjectileConfig, ProjectileFlight, ThrowQueue, own};
use crate::entity::systems::BlockSource;
use crate::item::enchant::with_enchantments;
use crate::server::game::blocks::set_block;
use crate::server::game::explosion::{light_tnt, prime_tnt};
use crate::server::game::item_use::ranged::charged;
use crate::server::game::world_stack;
use crate::world::rules::{Difficulty, GameRules};

fn flag(a: &mut Arena, mob: Entity, index: u32) -> bool {
    a.world()
        .get::<ActorFlags>(mob)
        .unwrap()
        .get(index)
        .unwrap()
}

/// `equipment`, `attack`, `behavior.melee_box_attack`, `on_target_acquired`,
/// `angry`, `on_target_escape`: a vindicator holds an iron axe, turns angry
/// at a survival player, hits it for its 8 plus what the axe adds, and calms
/// once the player is out of reach of its goals.
#[test]
fn a_vindicator_attacks_with_its_axe_while_angry() {
    let mut a = floor(340, Difficulty::Normal, GameMode::Survival);
    let player = tough_player(&mut a);
    let mob = a.adult(VINDICATOR, GROUND);
    assert_eq!(held(&mut a, mob).unwrap().0, "minecraft:iron_axe");
    plain_weapon(&mut a, mob);
    assert!(!flag(&mut a, mob, actor_flags::ANGRY));
    a.move_player(GROUND + DVec3::X * 5.0);
    let axe = unastar_data::melee::attack_damage(Some("minecraft:iron_axe"))
        - unastar_data::melee::attack_damage(None);
    let hurt = (0..200).find_map(|_| {
        let before = health(&mut a, player);
        a.ticks(1);
        let lost = before - health(&mut a, player);
        (lost > 0.0).then_some(lost)
    });
    assert_eq!(hurt, Some(8.0 + axe));
    assert!(flag(&mut a, mob, actor_flags::ANGRY));
    a.move_player(GROUND + DVec3::X * 200.0);
    let calmed = (0..100).any(|_| {
        a.ticks(1);
        !flag(&mut a, mob, actor_flags::ANGRY)
    });
    assert!(calmed, "still angry without a target");
}

/// `must_see_forget_duration`: a vindicator forgets whom it has not seen for its 40
/// seconds, although its target made it angry and so rebuilt its goals.
#[test]
fn an_angry_vindicator_forgets_whom_it_cannot_see() {
    let mut a = floor(342, Difficulty::Normal, GameMode::Survival);
    // Nobody else comes and hurts it in that time.
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    tough_player(&mut a);
    let mob = a.adult(VINDICATOR, GROUND);
    freeze(&mut a, mob);
    a.move_player(GROUND + DVec3::X * 6.0);
    wait(&mut a, 100, "it is angry", |a| {
        flag(a, mob, actor_flags::ANGRY)
    });
    for y in 64..70 {
        for z in -12..=12 {
            set_block(
                a.world(),
                IVec3::new(3, y, z),
                block("minecraft:stone"),
                false,
            );
        }
    }
    a.ticks(780);
    assert!(
        target(&mut a, mob).is_some(),
        "it still knows of the player"
    );
    a.ticks(40);
    assert!(
        target(&mut a, mob).is_none(),
        "it saw nobody for 40 seconds"
    );
}

/// `nameable`: summoned by the name "Johnny" a vindicator attacks a cow but
/// no other illager; another name stops it; other spellings do nothing.
#[test]
fn a_vindicator_named_johnny_attacks_everything_but_illagers() {
    for (name, hunts) in [("Johnny", true), ("johnny", false)] {
        let mut a = floor(341, Difficulty::Normal, GameMode::Creative);
        let evoker = still(&mut a, EVOKER, GROUND + DVec3::X * 2.0);
        let cow = still(&mut a, "minecraft:cow", GROUND - DVec3::X * 4.0);
        let line = format!("summon vindicator {name} 0.5 64 0.5");
        let output = execute(a.world(), CommandSource::server(), &line);
        assert!(output.is_success(), "{line}");
        let world = a.world();
        let mob = world
            .query::<(Entity, &MobKind)>()
            .iter(world)
            .find(|(_, kind)| &*kind.0.identifier == VINDICATOR)
            .map(|(mob, _)| mob)
            .unwrap();
        let before = health(&mut a, cow);
        let mut targets = Vec::new();
        for _ in 0..100 {
            a.ticks(1);
            targets.extend(target(&mut a, mob));
        }
        assert_eq!(targets.contains(&cow), hunts, "{name}");
        assert!(!targets.contains(&evoker), "{name} attacks its kin");
        if !hunts {
            continue;
        }
        assert!(a.world().get_entity(cow).is_err() || health(&mut a, cow) < before);
        let pig = still(&mut a, "minecraft:pig", GROUND + DVec3::Z * 4.0);
        name_mob(a.world(), mob, "Bob", None);
        a.ticks(60);
        assert_ne!(target(&mut a, mob), Some(pig), "Bob attacks a pig");
    }
}

/// `annotation.break_door`: a vindicator that came for a raid breaks the
/// wooden door between it and its target after 30 seconds on normal, and not
/// on easy.
#[test]
fn a_raiding_vindicator_breaks_doors_from_normal_up() {
    const DOOR: IVec3 = IVec3::new(3, 64, 0);
    let stone = block("minecraft:stone");
    let (lower, upper) = super::spawnable_facets::oak_door_halves();
    for (difficulty, breaks) in [(Difficulty::Easy, false), (Difficulty::Normal, true)] {
        let mut a = arena(342, difficulty, GameMode::Survival, move |pos| {
            if pos.x != DOOR.x || !(64..=66).contains(&pos.y) {
                return None;
            }
            Some(match (pos.z, pos.y) {
                (0, 64) => lower,
                (0, 65) => upper,
                _ => stone,
            })
        });
        let player = tough_player(&mut a);
        a.move_player(GROUND + DVec3::X * 6.0);
        let mob = summon(&mut a, VINDICATOR, "minecraft:spawn_for_raid", GROUND, 0.0);
        let config = *a.world().get::<BreakDoorConfig>(mob).unwrap();
        assert_eq!(config.break_ticks, 30 * TICKS_PER_SECOND as u32);
        let blow = hit(1.0, ActorDamageCause::EntityAttack, Some(player));
        combat::hurt_mob(a.world(), mob, blow);
        let broken = (1..=1200u64).find(|_| {
            a.ticks(1);
            a.world().block_at(DOOR) != Some(lower)
        });
        assert_eq!(broken.is_some(), breaks, "{difficulty:?}: {broken:?}");
        assert!(broken.is_none_or(|at| at > 600), "after {broken:?} ticks");
    }
}

/// Arrows in flight or stuck.
fn arrows(a: &mut Arena) -> Vec<Entity> {
    let world = a.world();
    world
        .query_filtered::<(Entity, &MobKind), With<ProjectileFlight>>()
        .iter(world)
        .filter(|(_, kind)| &*kind.0.identifier == "minecraft:arrow")
        .map(|(arrow, _)| arrow)
        .collect()
}

/// `behavior.charge_held_item`, `behavior.ranged_attack`, `shooter`: what its viewers are
/// told of a pillager 5 blocks from its target, from the first tick it loads its crossbow
/// to its second shot, against BDS 1.26.71: the share that is loaded, tick by tick, the
/// sounds, the crossbow in its hand and the flags. Shots are 46 ticks apart, and hurt.
/// (It is held in place, as BDS's was.)
#[test]
fn a_pillager_loads_and_shoots_as_on_bds() {
    let recording: serde_json::Value =
        serde_json::from_str(include_str!("../ai/testdata/bds-1.26.71-pillager.json")).unwrap();
    let of = |name: &str| -> Vec<String> {
        recording["loading"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row[0] == name)
            .map(|row| row[1].to_string().trim_matches('"').to_owned())
            .collect()
    };
    let mut a = floor(343, Difficulty::Normal, GameMode::Survival);
    let player = tough_player(&mut a);
    a.move_player(GROUND + DVec3::X * 5.0);
    let mob = a.adult(PILLAGER, GROUND);
    assert_eq!(held(&mut a, mob).unwrap().0, "minecraft:crossbow");
    plain_weapon(&mut a, mob);
    freeze(&mut a, mob);
    a.packets();
    let (mut amounts, mut uses, mut loaded, mut aims) = (vec![0], vec![], vec![], vec![]);
    let (mut shots, mut sounds) = (Vec::new(), Vec::new());
    let mut seen = std::collections::HashSet::new();
    let mut last = (false, false, false);
    for tick in 1..=300u64 {
        a.ticks(1);
        let amount = data(&mut a, mob, ids::CHARGE_AMOUNT).unwrap();
        if amounts.last() != Some(&amount) {
            amounts.push(amount);
        }
        let now = (
            flag(&mut a, mob, actor_flags::USINGITEM),
            flag(&mut a, mob, actor_flags::CHARGED),
            flag(&mut a, mob, actor_flags::FACING_TARGET_TO_RANGE_ATTACK),
        );
        assert!(!flag(&mut a, mob, actor_flags::CHARGING));
        assert_eq!(now.1, charged(mainhand(a.world(), mob).unwrap()));
        for (list, now, last) in [
            (&mut uses, now.0, last.0),
            (&mut loaded, now.1, last.1),
            (&mut aims, now.2, last.2),
        ] {
            if now != last {
                list.push(now.to_string());
            }
        }
        last = now;
        for arrow in arrows(&mut a) {
            if seen.insert(arrow) {
                let config = a.world().get::<ProjectileConfig>(arrow).unwrap();
                assert!((config.0.power - 1.6).abs() < 1e-6, "a mob's arrow");
                shots.push(tick);
            }
        }
        for packet in a.packets() {
            if let McpePacketData::LevelSoundEventPacket(sound) = packet
                && ["crossbow", "shoot"]
                    .iter()
                    .any(|name| sound.sound_event.starts_with(name))
            {
                sounds.push(sound.sound_event.to_string());
            }
        }
    }
    let amounts: Vec<String> = amounts.iter().map(ToString::to_string).collect();
    for (name, ours) in [
        ("amount", amounts),
        ("uses it", uses),
        ("is loaded", loaded),
        ("aims", aims),
        ("sound", sounds),
    ] {
        let bds = of(name);
        assert!(bds.len() >= 3, "{name}");
        assert_eq!(ours[..bds.len()], bds, "{name}");
    }
    let mut gaps = Vec::new();
    for row in recording["arrows"].as_array().unwrap() {
        gaps.extend(
            row[1]
                .as_array()
                .unwrap()
                .iter()
                .map(|gap| gap.as_u64().unwrap()),
        );
    }
    assert!(
        !gaps.is_empty() && gaps.iter().all(|gap| *gap == 46),
        "{gaps:?}"
    );
    assert!(shots.len() >= 4, "{shots:?}");
    assert!(
        shots.windows(2).all(|pair| pair[1] - pair[0] == 46),
        "{shots:?}"
    );
    assert!(health(&mut a, player) < 10_000.0, "no arrow hit");
}

/// `behavior.celebrate`: each kind that celebrates jumps every 20 to 70 ticks for thirty
/// seconds, evenly drawn as the authored range says, and then stops.
#[test]
fn raiders_celebrate_as_long_and_as_often_as_on_bds() {
    let recording: serde_json::Value =
        serde_json::from_str(include_str!("../ai/testdata/bds-1.26.71-pillager.json")).unwrap();
    let kinds = recording["celebrating"].as_array().unwrap();
    assert!(kinds.len() >= 5);
    for row in kinds {
        let number = |at: usize| row[at].as_u64().unwrap();
        assert!(
            number(1) >= 20 && number(2) <= 70 && number(3) <= 603,
            "{row}"
        );
        let kind = format!("minecraft:{}", row[0].as_str().unwrap());
        let mut a = floor(351, Difficulty::Normal, GameMode::Creative);
        a.move_player(GROUND + DVec3::Z * 20.0);
        let mobs: Vec<Entity> = (0..4)
            .map(|n| a.adult(&kind, GROUND + DVec3::X * (4.0 * f64::from(n) - 6.0)))
            .collect();
        a.ticks(2);
        for &mob in &mobs {
            fire(&mut a, mob, "minecraft:start_celebrating");
        }
        let mut jumped = vec![Vec::new(); mobs.len()];
        let mut high = vec![false; mobs.len()];
        for tick in 0..700u64 {
            a.ticks(1);
            for (index, &mob) in mobs.iter().enumerate() {
                let up = a.feet(mob).y > GROUND.y + 0.01;
                if up && !high[index] {
                    jumped[index].push(tick);
                }
                high[index] = up;
            }
        }
        for jumps in jumped {
            // A witch has other things to do between, here as on BDS.
            if kind.ends_with("witch") {
                assert!(jumps.len() >= 2, "{jumps:?}");
                continue;
            }
            assert!(
                jumps.last().is_none_or(|last| *last <= 603),
                "{kind}: {jumps:?}"
            );
            for pair in jumps.windows(2) {
                // A jump is noticed when the feet leave the ground, a tick late at most.
                assert!(
                    (19..=71).contains(&(pair[1] - pair[0])),
                    "{kind}: {jumps:?}"
                );
            }
            assert!(jumps.len() >= 8, "{kind}: {jumps:?}");
        }
    }
}

/// `environment_sensor`, `attack`, `behavior.melee_box_attack`: a pillager
/// under water drops its ranged goal and hits for 3 plus nothing for its
/// crossbow, and takes the bow up again on land.
#[test]
fn a_pillager_fights_by_hand_under_water() {
    let water = block("minecraft:water");
    let mut a = arena(344, Difficulty::Normal, GameMode::Survival, move |pos| {
        ((64..=70).contains(&pos.y) && pos.x < 6).then_some(water)
    });
    let player = tough_player(&mut a);
    a.move_player(GROUND + DVec3::X * 1.5);
    let mob = a.adult(PILLAGER, GROUND);
    plain_weapon(&mut a, mob);
    without::<FloatGoal>(&mut a, mob);
    let hurt = (0..200).find_map(|_| {
        a.world().get_mut::<Health>(player).unwrap().current = 10_000.0;
        a.ticks(1);
        let lost = 10_000.0 - health(&mut a, player);
        (lost > 2.5).then_some(lost)
    });
    let crossbow = unastar_data::melee::attack_damage(Some("minecraft:crossbow"))
        - unastar_data::melee::attack_damage(None);
    assert_eq!(hurt, Some(3.0 + crossbow));
    assert!(a.world().get::<RangedAttackGoal>(mob).is_none());
    assert!(a.world().get::<MeleeAttackGoal>(mob).is_some());
    assert!(arrows(&mut a).is_empty());
    let world = a.world();
    world
        .get_mut::<crate::entity::components::Position>(mob)
        .unwrap()
        .0 = GROUND + DVec3::X * 9.0;
    a.ticks(3);
    assert!(a.world().get::<RangedAttackGoal>(mob).is_some());
    assert!(a.world().get::<MeleeAttackGoal>(mob).is_none());
}

/// A mob without a mind whose attacks the event of `on_hurt` gives it: a patrolling
/// pillager that is calm, or a blaze that did not get its first event.
fn unarmed(a: &mut Arena, kind: &str) -> Entity {
    let mob = if kind == "pillager" {
        let mob = summon(
            a,
            PILLAGER,
            "minecraft:spawn_as_patrol_follower",
            GROUND,
            0.0,
        );
        fire(a, mob, "minecraft:calm");
        mob
    } else {
        let blaze = format!("minecraft:{kind}");
        spawn_mob(a.world(), &blaze, GROUND, 0.0, SpawnCause::Event).unwrap()
    };
    without::<MobBrain>(a, mob);
    a.world().entity_mut(mob).insert(Health::new(10_000.0));
    a.ticks(1);
    assert!(!armed(a, mob), "{kind}");
    mob
}

fn armed(a: &mut Arena, mob: Entity) -> bool {
    let mob = a.world().entity(mob);
    mob.contains::<RangedAttackGoal>() || mob.contains::<TargetNearbySensorConfig>()
}

/// Deal `mob` the blow the recording calls `by`, and wait until it landed.
fn strike(a: &mut Arena, mob: Entity, by: &str) {
    let player = tough_player(a);
    let stand = GROUND - DVec3::Z * 4.0;
    a.move_player(stand);
    let tnt = IVec3::new(0, GROUND.y as i32, 3);
    let mut wait = 1;
    // `owner` shot or threw `what`, which is on its way.
    let shot = |a: &mut Arena, what: &str, owner: Entity| {
        let world = a.world();
        let from = GROUND + DVec3::new(0.0, 0.9, -2.5);
        let flying = spawn_mob(world, what, from, 0.0, SpawnCause::Spawned).unwrap();
        world.entity_mut(flying).insert(Velocity(DVec3::Z));
        own(world, flying, owner);
        10
    };
    match by {
        "a player" => {
            a.move_player(GROUND - DVec3::Z * 2.0);
            combat::player_attack(a.world(), player, mob, &Default::default());
        }
        // Used from the hand, as a client does it.
        "a snowball of a player" | "an egg of a player" => {
            let item = if by.contains("egg") {
                "egg"
            } else {
                "snowball"
            };
            a.hold(&format!("minecraft:{item}"), 16);
            let world = a.world();
            world.entity_mut(player).insert(Rotation::new(0.0, 8.0));
            world.resource_mut::<ThrowQueue>().0.push(player);
            wait = 10;
        }
        "an arrow of a player" => wait = shot(a, "minecraft:arrow", player),
        "a skeleton" => {
            let skeleton = still(a, "minecraft:skeleton", stand);
            wait = shot(a, "minecraft:arrow", skeleton);
        }
        "a snowball of a snow golem" => {
            let golem = still(a, "minecraft:snow_golem", stand);
            wait = shot(a, "minecraft:snowball", golem);
        }
        "an iron golem" => {
            let golem = still(a, "minecraft:iron_golem", GROUND + DVec3::X * 3.0);
            let blow = hit(10.0, ActorDamageCause::EntityAttack, Some(golem));
            combat::hurt_mob(a.world(), mob, blow);
        }
        "a fall" | "fire" | "water" => {
            let cause = match by {
                "a fall" => ActorDamageCause::Fall,
                "fire" => ActorDamageCause::FireTick,
                _ => ActorDamageCause::Drowning,
            };
            combat::hurt_mob(a.world(), mob, hit(1.0, cause, None));
        }
        "TNT a player lit" => {
            a.set_block(tnt, "minecraft:tnt");
            assert!(light_tnt(a.world(), tnt, player));
            wait = 90;
        }
        "TNT redstone lit" => {
            prime_tnt(a.world(), tnt, None).unwrap();
            wait = 90;
        }
        "thorns of a player" => {
            let mut armour = ArmourInventory::new();
            let pieces = ["helmet", "chestplate", "leggings", "boots"];
            for (slot, piece) in pieces.into_iter().enumerate() {
                let piece = world_stack(a.world(), &format!("minecraft:netherite_{piece}"), 1);
                let piece = with_enchantments(&piece.unwrap(), [(Enchantment::Thorns, 3_u8)]);
                armour.set_slot(slot, piece).unwrap();
            }
            a.world().entity_mut(player).insert(armour);
            // Nine blows of ten are answered.
            for _ in 0..20 {
                let blow = hit(10.0, ActorDamageCause::EntityAttack, Some(mob));
                hurt_player(a.world(), player, &blow);
                if a.world().get::<LastHurt>(mob).is_some() {
                    break;
                }
                a.ticks(20);
            }
        }
        _ => panic!("{by}: not known here"),
    }
    a.ticks(wait);
}

/// `on_hurt`, `on_hurt_by_player`: a calm patrolling pillager takes up its crossbow again
/// and a blaze gets its attacks after a player's blow, throw, shot, TNT or Thorns, by
/// either component, and after nobody else's and nothing else, as on BDS 1.26.71. How
/// often Thorns fires them there is not ours (the parity rows).
#[test]
fn a_calm_patrolling_pillager_fights_again_when_hurt() {
    let recording: serde_json::Value =
        serde_json::from_str(include_str!("../ai/testdata/bds-1.26.71-hurts.json")).unwrap();
    let struck = recording["struck"].as_array().unwrap();
    assert_eq!(struck.len(), 26);
    for row in struck {
        let [kind, by] = ["struck", "by"].map(|key| row[key].as_str().unwrap());
        let of_a_player = by.contains("player");
        // Both components fire on a hit, or neither does.
        for tick in row["events"].as_array().unwrap() {
            let [hits, events] = [0, 1].map(|at| tick[at].as_u64().unwrap());
            if by.contains("thorns") {
                assert!(events >= 2 * hits, "{row}");
            } else {
                assert_eq!(events, if of_a_player { 2 * hits } else { 0 }, "{row}");
            }
        }
        // A blaze does not mind falls and fire, nor a pillager a little water.
        if row["hits"] == 0 {
            continue;
        }
        for trigger in ["on_hurt", "on_hurt_by_player"] {
            let mut a = floor(345, Difficulty::Normal, GameMode::Survival);
            let mob = unarmed(&mut a, kind);
            if trigger == "on_hurt" {
                without::<OnHurtByPlayer>(&mut a, mob);
            } else {
                without::<OnHurt>(&mut a, mob);
            }
            strike(&mut a, mob, by);
            assert!(a.world().get::<LastHurt>(mob).is_some(), "missed: {row}");
            assert_eq!(armed(&mut a, mob), of_a_player, "{trigger}: {row}");
        }
    }
}

/// `on_hurt`, `on_hurt_by_player`: a throw without damage that a damage sensor turns into
/// a deadly one fires neither on the mob it killed, but both on one that lives.
#[test]
fn a_throw_that_kills_fires_no_on_hurt() {
    for (left, dies) in [(10_000.0, false), (1.0, true)] {
        let mut a = floor(346, Difficulty::Normal, GameMode::Survival);
        let mob = unarmed(&mut a, "pillager");
        let harsh = SensorTrigger {
            cause: None,
            filter: None,
            event: None,
            sound: None,
            deals: DealsDamageRule::Yes,
            damage_modifier: 5.0,
            damage_multiplier: 1.0,
        };
        let sensor = DamageSensorConfig {
            triggers: [harsh].into(),
        };
        let world = a.world();
        world.entity_mut(mob).insert((Health::new(left), sensor));
        strike(&mut a, mob, "a snowball of a player");
        assert_eq!(health(&mut a, mob), (left - 5.0).max(0.0));
        assert_eq!(a.world().get::<Dead>(mob).is_some(), dies);
        assert_eq!(armed(&mut a, mob), !dies, "dies: {dies}");
    }
}

/// `on_hurt`, `on_hurt_by_player`: a player's throw fires each of them once, with damage
/// or without. Every firing of the event that both name here is heard.
#[test]
fn a_players_throw_fires_each_hurt_event_once() {
    let trigger = || TargetTrigger {
        event: Some(SelfEvent("minecraft:donkey_saddled".into())),
        filter: None,
    };
    for by in [
        "an egg of a player",
        "a snowball of a player",
        "an arrow of a player",
    ] {
        for (any, by_player) in [(true, false), (false, true), (true, true)] {
            let mut a = floor(347, Difficulty::Normal, GameMode::Survival);
            let mob = still(&mut a, "minecraft:donkey", GROUND);
            a.world().entity_mut(mob).insert(Health::new(10_000.0));
            if any {
                a.world().entity_mut(mob).insert(OnHurt(trigger()));
            }
            if by_player {
                a.world().entity_mut(mob).insert(OnHurtByPlayer(trigger()));
            }
            a.packets();
            strike(&mut a, mob, by);
            assert!(a.world().get::<LastHurt>(mob).is_some(), "missed: {by}");
            let fired = a
                .packets()
                .iter()
                .filter(|packet| {
                    matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                        if sound.sound_event.to_string() == "saddle")
                })
                .count();
            let expected = usize::from(any) + usize::from(by_player);
            assert_eq!(fired, expected, "{by}: {any}, {by_player}");
        }
    }
}

/// `behavior.charge_held_item`, `shooter`: a pillager's crossbow has its
/// enchantments as a player's does. Quick Charge III loads in 10 ticks with
/// its own sounds; Multishot shoots three arrows, Piercing on each.
#[test]
fn a_pillagers_crossbow_enchantments_act_as_a_players() {
    let mut a = floor(349, Difficulty::Normal, GameMode::Survival);
    tough_player(&mut a);
    a.move_player(GROUND + DVec3::X * 6.0);
    let mob = a.adult(PILLAGER, GROUND);
    let world = a.world();
    let crossbow = with_enchantments(
        &world_stack(world, "minecraft:crossbow", 1).unwrap(),
        [
            (Enchantment::QuickCharge, 3_u8),
            (Enchantment::Multishot, 1_u8),
            (Enchantment::Piercing, 2_u8),
        ],
    );
    let mut gear = world.get_mut::<MobEquipment>(mob).unwrap();
    gear.set(GearSlot::Mainhand, crossbow, false);
    a.packets();
    let (mut begun, mut loaded) = (None, None);
    let shot = (1..=200u64).find(|&tick| {
        a.ticks(1);
        if begun.is_none() && flag(&mut a, mob, actor_flags::USINGITEM) {
            begun = Some(tick);
        }
        if loaded.is_none() && charged(mainhand(a.world(), mob).unwrap()) {
            loaded = Some(tick);
        }
        !arrows(&mut a).is_empty()
    });
    // The first of the ten ticks already shows it loading.
    assert_eq!(loaded.unwrap() - begun.unwrap(), 9);
    assert!(shot.is_some(), "it never shot");
    let shots = arrows(&mut a);
    assert_eq!(shots.len(), 3);
    for arrow in shots {
        let enchants = a.world().get::<ArrowEnchants>(arrow).unwrap();
        assert_eq!(enchants.piercing, 2);
    }
    let held = mainhand(a.world(), mob).unwrap().clone();
    assert!(!charged(&held), "unloaded by the shot");
    assert_eq!(held.enchantment_level(Enchantment::Multishot), 1);
    let sounds = a.packets().iter().any(|packet| {
        matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
            if &*sound.sound_event == "crossbow.quick_charge.end")
    });
    assert!(sounds, "Quick Charge has its own sounds");
}

/// `behavior.charge_held_item`: a pillager without a crossbow, or with some
/// other item in hand, never shoots.
#[test]
fn a_pillager_without_a_crossbow_never_shoots() {
    for item in [None, Some("minecraft:iron_sword")] {
        let mut a = floor(347, Difficulty::Normal, GameMode::Survival);
        let player = tough_player(&mut a);
        a.move_player(GROUND + DVec3::X * 6.0);
        let mob = a.adult(PILLAGER, GROUND);
        let world = a.world();
        let held = item.map(|item| world_stack(world, item, 1).unwrap());
        let mut gear = MobEquipment::default();
        gear.set(GearSlot::Mainhand, held.unwrap_or_default(), false);
        world.entity_mut(mob).insert(gear);
        let mut hunted = false;
        for _ in 0..200 {
            a.ticks(1);
            hunted |= target(&mut a, mob) == Some(player);
            assert!(arrows(&mut a).is_empty(), "shot with {item:?}");
        }
        assert!(hunted, "it had a target");
    }
}

/// `on_target_escape`: a patrolling pillager puts its crossbow attack away
/// once its target is gone.
#[test]
fn a_patrolling_pillager_calms_when_it_loses_its_target() {
    let mut a = floor(349, Difficulty::Normal, GameMode::Survival);
    let player = tough_player(&mut a);
    let event = "minecraft:spawn_as_patrol_follower";
    let mob = summon(&mut a, PILLAGER, event, GROUND, 0.0);
    a.move_player(GROUND + DVec3::X * 6.0);
    let found = (0..200).any(|_| {
        a.ticks(1);
        target(&mut a, mob) == Some(player)
    });
    assert!(found, "it never saw the player");
    assert!(a.world().get::<RangedAttackGoal>(mob).is_some());
    *a.world().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
    a.ticks(5);
    assert_eq!(target(&mut a, mob), None);
    assert!(a.world().get::<RangedAttackGoal>(mob).is_none());
}

/// `is_illager_captain`, `variant`, `equipment`, `loot`: captains show the
/// captain's flag and variant and wear the illager banner (data 15) on the chest beside their
/// weapon; others do neither. A player's kill always gets the banner and an
/// ominous bottle.
#[test]
fn illager_captains_show_it() {
    for (identifier, weapon) in [
        (PILLAGER, "minecraft:crossbow"),
        (VINDICATOR, "minecraft:iron_axe"),
    ] {
        let mut a = floor(346, Difficulty::Normal, GameMode::Creative);
        let plain = a.adult(identifier, GROUND + DVec3::X * 8.0);
        assert!(!flag(&mut a, plain, actor_flags::IS_ILLAGER_CAPTAIN));
        let gear = a.world().get::<MobEquipment>(plain).unwrap();
        assert!(gear.get(GearSlot::Chest).is_empty());
        let event = "minecraft:spawn_as_illager_captain";
        let captain = summon(&mut a, identifier, event, GROUND, 0.0);
        assert!(flag(&mut a, captain, actor_flags::IS_ILLAGER_CAPTAIN));
        let variant = jolyne::valentine::actor_data_i_ds::VARIANT;
        assert_eq!(data(&mut a, plain, variant), Some(0), "{identifier}");
        assert_eq!(data(&mut a, captain, variant), Some(1), "{identifier}");
        assert_eq!(held(&mut a, captain).unwrap().0, weapon);
        let gear = a.world().get::<MobEquipment>(captain).unwrap();
        let banner = gear.get(GearSlot::Chest);
        assert_eq!((banner.item_id(), banner.damage), ("minecraft:banner", 15));
        assert_eq!(gear.drop_chance(GearSlot::Chest), Some(1.0));
        a.move_player(GROUND - DVec3::X * 2.0);
        let player = a.player;
        let world = a.world();
        world.get_mut::<Health>(captain).unwrap().current = 0.1;
        combat::player_attack(world, player, captain, &Default::default());
        let drops = a.take_drops();
        for item in ["minecraft:banner", "minecraft:ominous_bottle"] {
            let dropped = (item.to_owned(), 1);
            assert!(drops.contains(&dropped), "{identifier}: {drops:?}");
        }
    }
}

/// `equipment`: of a captain's gear, a banner and a weapon, the banner goes
/// to the slot that always drops and the weapon to the hand.
#[test]
fn a_captains_banner_goes_beside_its_weapon() {
    let mut a = floor(348, Difficulty::Normal, GameMode::Creative);
    for (item, slot) in [
        ("minecraft:banner", GearSlot::Chest),
        ("minecraft:crossbow", GearSlot::Mainhand),
        ("minecraft:iron_axe", GearSlot::Mainhand),
    ] {
        let stack = world_stack(a.world(), item, 1).unwrap();
        assert_eq!(table_slot(&stack), slot, "{item}");
    }
}

/// A mob whose target goal has fewer entries than the one its target matched, as after an
/// event that gave it another goal, goes on with its target.
#[test]
fn a_target_whose_entry_is_gone_is_kept() {
    let mut a = floor(343, Difficulty::Normal, GameMode::Creative);
    let zombie = a.adult("minecraft:zombie", GROUND);
    freeze(&mut a, zombie);
    let villager = still(&mut a, "minecraft:villager_v2", GROUND + DVec3::X * 4.0);
    let hunts = (0..400).any(|_| {
        a.ticks(1);
        target(&mut a, zombie) == Some(villager)
    });
    assert!(hunts, "it never saw the villager");
    let mut mob = a.world().entity_mut(zombie);
    let mut goal = mob.get_mut::<NearestAttackableTargetGoal>().unwrap();
    assert!(goal.base.entries.len() > 1, "the villager is not its first");
    let first: Vec<_> = goal.base.entries.iter().take(1).cloned().collect();
    goal.base.entries = first.into();
    goal.reselect_targets = false;
    a.ticks(5);
    assert_eq!(target(&mut a, zombie), Some(villager));
}
