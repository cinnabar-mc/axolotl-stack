//! The vindicator (its axe, its anger, "Johnny", the doors it breaks for a
//! raid) and the pillager (its crossbow, its fists under water).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{McpePacketData, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_rules::ids::Enchantment;

use super::drowned::summon;
use super::facets::{Arena, arena, block, floor};
use super::pets::wait;
use super::raiders::{
    EVOKER, GROUND, PILLAGER, VINDICATOR, data, freeze, health, held, hit, plain_weapon, still,
    target, tough_player, without,
};
use crate::command::{CommandSource, execute};
use crate::entity::components::{GameMode, Health, RuntimeId};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::combat;
use crate::entity::mob::components::doors::BreakDoorConfig;
use crate::entity::mob::components::{
    FloatGoal, MeleeAttackGoal, NearestAttackableTargetGoal, OnHurt, OnHurtByPlayer,
    RangedAttackGoal,
};
use crate::entity::mob::gear::spawn::table_slot;
use crate::entity::mob::gear::{GearSlot, MobEquipment, mainhand};
use crate::entity::mob::interaction::naming::name_mob;
use crate::entity::mob::{MobKind, constants::TICKS_PER_SECOND};
use crate::entity::projectile::enchanted::ArrowEnchants;
use crate::entity::projectile::{ProjectileConfig, ProjectileFlight};
use crate::entity::systems::BlockSource;
use crate::item::enchant::with_enchantments;
use crate::server::game::blocks::set_block;
use crate::server::game::item_use::ranged::{CROSSBOW_LOAD_TICKS, charged};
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

/// `behavior.charge_held_item`, `behavior.ranged_attack`, `shooter`: with a
/// target 6 blocks away a pillager loads its crossbow for 25 ticks with the
/// crossbow's sounds, shoots it a second later as a mob's crossbow arrow,
/// and loads it again; the arrows hurt. (It is held in place: free, it walks
/// up to its target between two shots, and an arrow shot from there hits in
/// the tick it is shot.)
#[test]
fn a_pillager_loads_its_crossbow_before_every_shot() {
    let mut a = floor(343, Difficulty::Normal, GameMode::Survival);
    let player = tough_player(&mut a);
    a.move_player(GROUND + DVec3::X * 6.0);
    let mob = a.adult(PILLAGER, GROUND);
    assert_eq!(held(&mut a, mob).unwrap().0, "minecraft:crossbow");
    plain_weapon(&mut a, mob);
    freeze(&mut a, mob);
    a.packets();
    // Tick by tick: loading, loaded, and the arrows so far.
    let (mut started, mut loaded, mut shots) = (Vec::new(), Vec::new(), Vec::new());
    let mut seen = std::collections::HashSet::new();
    let (mut was_loading, mut was_loaded) = (false, false);
    for tick in 1..=300u64 {
        a.ticks(1);
        let loading = flag(&mut a, mob, actor_flags::CHARGING);
        let is_loaded = charged(mainhand(a.world(), mob).unwrap());
        assert_eq!(flag(&mut a, mob, actor_flags::CHARGED), is_loaded);
        if loading && !was_loading {
            started.push(tick);
        }
        if is_loaded && !was_loaded {
            loaded.push(tick);
        }
        for arrow in arrows(&mut a) {
            if seen.insert(arrow) {
                assert!(was_loaded && !is_loaded, "shot unloaded at {tick}");
                let config = a.world().get::<ProjectileConfig>(arrow).unwrap();
                assert!((config.0.power - 1.6).abs() < 1e-6, "a mob's arrow");
                shots.push(tick);
            }
        }
        (was_loading, was_loaded) = (loading, is_loaded);
    }
    assert!(shots.len() >= 4, "{started:?} {loaded:?} {shots:?}");
    for (shot, ready) in shots.iter().zip(&loaded) {
        // An interval of one second, a tick to reload and one to begin.
        assert_eq!(shot - ready, 23, "{loaded:?} {shots:?}");
    }
    for (ready, begun) in loaded.iter().zip(&started) {
        assert_eq!(ready - begun, CROSSBOW_LOAD_TICKS);
    }
    assert!(health(&mut a, player) < 10_000.0, "no arrow hit");
    let id = a.world().get::<RuntimeId>(mob).unwrap().0;
    let sounds: Vec<String> = a
        .packets()
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) if sound.actor_unique_id == id => {
                Some(sound.sound_event.to_string())
            }
            _ => None,
        })
        .filter(|sound| sound.starts_with("crossbow") || sound == "shoot")
        .collect();
    assert_eq!(
        sounds[..4],
        [
            "crossbow.loading.start",
            "crossbow.loading.middle",
            "crossbow.loading.end",
            "shoot"
        ]
    );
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

/// `on_hurt`, `on_hurt_by_player`: a patrolling pillager that calmed has no
/// attack until a player's hit gives it its crossbow attack back; each trigger
/// does it alone, and no other hit does (BDS 1.26.71 fired neither for an iron
/// golem's hit or nobody's, and both for a player's).
#[test]
fn a_calm_patrolling_pillager_fights_again_when_hurt() {
    for (by_player, trigger, wakes) in [
        (false, "on_hurt", false),
        (true, "on_hurt", true),
        (true, "on_hurt_by_player", true),
        (false, "on_hurt_by_player", false),
    ] {
        let mut a = floor(345, Difficulty::Normal, GameMode::Creative);
        let event = "minecraft:spawn_as_patrol_follower";
        let mob = summon(&mut a, PILLAGER, event, GROUND, 0.0);
        if trigger == "on_hurt" {
            without::<OnHurtByPlayer>(&mut a, mob);
        } else {
            without::<OnHurt>(&mut a, mob);
        }
        let world = a.world();
        let events = &world.get::<MobKind>(mob).unwrap().0.events;
        let calm = events.event("minecraft:calm").unwrap();
        crate::entity::mob::events::fire_event(world, mob, &calm, None).unwrap();
        a.ticks(1);
        assert!(a.world().get::<RangedAttackGoal>(mob).is_none());
        let blow = combat::Hit {
            by_player,
            ..hit(1.0, ActorDamageCause::Fall, None)
        };
        combat::hurt_mob(a.world(), mob, blow);
        a.ticks(1);
        assert_eq!(
            a.world().get::<RangedAttackGoal>(mob).is_some(),
            wakes,
            "{trigger}, by a player: {by_player}"
        );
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
        if begun.is_none() && flag(&mut a, mob, actor_flags::CHARGING) {
            begun = Some(tick);
        }
        if loaded.is_none() && charged(mainhand(a.world(), mob).unwrap()) {
            loaded = Some(tick);
        }
        !arrows(&mut a).is_empty()
    });
    assert_eq!(loaded.unwrap() - begun.unwrap(), 10);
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
