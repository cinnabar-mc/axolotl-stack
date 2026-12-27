//! The snow golem and the iron golem: their native `AddActor`, the snow
//! golem's trail, melting, shearing and snowballs, the iron golem's targets,
//! hits and repair, by the vanilla definition. What BDS showed of them is
//! compared in [`super::measured_golems`]; building them is in
//! `server::game::golems`.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{McpePacketData, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::drowned::summon;
use super::facets::{Arena, SURFACE, floor};
use super::hostile::{assert_add_actor_matches, native};
use crate::entity::components::{
    ActiveEffect, EffectType, GameMode, Health, MainInventory, Position, Rotation, Velocity,
};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::ai::{MobBrain, provoke};
use crate::entity::mob::components::{
    CannotBeAttacked, HurtByTargetGoal, MeleeAttackGoal, NearestAttackableTargetGoal,
    RandomLookAroundGoal, RandomStrollGoal, TargetWhenPushedGoal,
};
use crate::entity::mob::gear::MobEquipment;
use crate::entity::mob::state::{AttackTarget, LastHurt};
use crate::entity::mob::*;
use crate::entity::systems::BlockSource;
use crate::world::ecs::ChunkData;
use crate::world::rules::{Difficulty, GameRules};
use crate::world::weather::WeatherLevels;

const SNOW_GOLEM: &str = "minecraft:snow_golem";
const IRON_GOLEM: &str = "minecraft:iron_golem";
const BLAZE: &str = "minecraft:blaze";
const GHAST: &str = "minecraft:ghast";
const SKELETON: &str = "minecraft:skeleton";
const CREEPER: &str = "minecraft:creeper";
const COW: &str = "minecraft:cow";
const SNOWBALL: &str = "minecraft:snowball";

const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);

/// The arena without natural spawning, its player in `mode`.
fn quiet(seed: u64, mode: GameMode) -> Arena {
    let mut a = floor(seed, Difficulty::Normal, mode);
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    a
}

pub(super) fn set_biome(a: &mut Arena, biome: &str) {
    let id = unastar_data::biomes::get(biome).expect(biome).id;
    let world = a.world();
    let mut chunks = world.query::<&mut ChunkData>();
    for mut chunk in chunks.iter_mut(world) {
        chunk.inner.set_biome(id);
    }
}

/// Drop the goals that move an idle mob around at random.
fn settle(a: &mut Arena, mob: Entity) {
    a.world()
        .entity_mut(mob)
        .remove::<(RandomStrollGoal, RandomLookAroundGoal)>();
}

/// A mob without its AI or gear, tough enough to outlive the test.
fn dummy(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let mob = a.adult(identifier, feet);
    a.world()
        .entity_mut(mob)
        .remove::<(MobBrain, MobEquipment)>()
        .insert(Health::new(10_000.0));
    mob
}

/// Put `mob` back at rest at `feet`.
fn hold(a: &mut Arena, mob: Entity, feet: DVec3) {
    a.world()
        .entity_mut(mob)
        .insert((Position(feet), Velocity(DVec3::ZERO)));
}

fn target(a: &mut Arena, mob: Entity) -> Option<Entity> {
    a.world().get::<AttackTarget>(mob).map(|target| target.0)
}

fn lost(a: &mut Arena, mob: Entity) -> f32 {
    let health = a.world().get::<Health>(mob).unwrap();
    health.max - health.current
}

fn block_name(a: &mut Arena, pos: IVec3) -> String {
    let world = a.world();
    let state = world.block_at(pos).unwrap();
    let entry = world.registry().get_by_runtime_id(state).unwrap();
    entry.string_id.clone()
}

/// The actors of `identifier` that are not in `known`, added to it.
fn new_actors(a: &mut Arena, identifier: &str, known: &mut Vec<Entity>) -> usize {
    let world = a.world();
    let fresh: Vec<Entity> = world
        .query::<(Entity, &MobKind)>()
        .iter(world)
        .filter(|(entity, kind)| {
            kind.0.identifier.as_ref() == identifier && !known.contains(entity)
        })
        .map(|(entity, _)| entity)
        .collect();
    known.extend(&fresh);
    fresh.len()
}

/// `health`, `movement`, `collision_box`, the flag components and the native
/// ambient and fall values of the four mobs, against the BDS summons.
#[test]
fn golem_blaze_and_ghast_add_actors_match_the_native_summons() {
    let summons: [(&str, &[u8]); 4] = [
        (
            SNOW_GOLEM,
            include_bytes!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/snow_golem.bin"
            ),
        ),
        (
            IRON_GOLEM,
            include_bytes!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/iron_golem.bin"
            ),
        ),
        (
            BLAZE,
            include_bytes!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/blaze.bin"
            ),
        ),
        (
            GHAST,
            include_bytes!(
                "../../../../../bds-extractor/captures/1.26.51/operator/summons/ghast.bin"
            ),
        ),
    ];
    for (identifier, bytes) in summons {
        let native = native(bytes);
        let mut a = quiet(1, GameMode::Creative);
        let feet = DVec3::new(
            f64::from(native.position.x),
            f64::from(native.position.y),
            f64::from(native.position.z),
        );
        let mob = a.adult(identifier, feet);
        assert_add_actor_matches(a.world(), identifier, mob, &native);
    }
}

/// `trail`: a snow golem leaves a snow layer where it stands in a biome below
/// 0.81, never in a hotter one or without `mobGriefing`, and only in air on a
/// block that holds snow on BDS (`minecraft:snow_layer/down` of
/// `support_holders.json`): not on ice, and nothing in mid-air.
#[test]
fn a_snow_golem_leaves_snow_where_it_walks() {
    for (biome, griefing, snows) in [
        ("minecraft:plains", true, true),
        ("minecraft:plains", false, false),
        ("minecraft:desert", true, false),
    ] {
        let mut a = quiet(2, GameMode::Creative);
        set_biome(&mut a, biome);
        a.world().resource_mut::<GameRules>().mob_griefing = griefing;
        a.set_block(IVec3::new(4, 64, 0), "minecraft:short_grass");
        a.set_block(IVec3::new(6, 63, 0), "minecraft:ice");
        let golem = dummy(&mut a, SNOW_GOLEM, GROUND);
        let layer = if snows {
            "minecraft:snow_layer"
        } else {
            "minecraft:air"
        };
        for (x, wanted) in [
            (0, layer),
            (2, layer),
            (4, "minecraft:short_grass"),
            (6, "minecraft:air"),
        ] {
            hold(&mut a, golem, GROUND + DVec3::X * f64::from(x));
            a.ticks(2);
            let found = block_name(&mut a, IVec3::new(x, 64, 0));
            assert_eq!(found, wanted, "{biome}, griefing {griefing}, x {x}");
        }
        // Knocked up or falling it leaves none, which would then fall: it is
        // still in the block it was put in when its trail is laid.
        for y in [65, 70] {
            hold(&mut a, golem, DVec3::new(8.5, f64::from(y), 0.5));
            a.ticks(1);
            let found = block_name(&mut a, IVec3::new(8, y, 0));
            assert_eq!(found, "minecraft:air", "{biome}, y {y}");
        }
    }
}

/// `hurt_on_condition`: heat above 1.0 melts a snow golem unless it has fire
/// resistance, and rain hurts it and the blaze as water does. An iron golem
/// minds neither, only lava.
#[test]
fn heat_and_rain_hurt_the_mobs_that_mind_them() {
    let cases = [
        (SNOW_GOLEM, "minecraft:plains", false, false, None),
        (
            SNOW_GOLEM,
            "minecraft:desert",
            false,
            false,
            Some(ActorDamageCause::Temperature),
        ),
        (SNOW_GOLEM, "minecraft:desert", false, true, None),
        (
            SNOW_GOLEM,
            "minecraft:plains",
            true,
            false,
            Some(ActorDamageCause::Drowning),
        ),
        (
            BLAZE,
            "minecraft:plains",
            true,
            false,
            Some(ActorDamageCause::Drowning),
        ),
        (BLAZE, "minecraft:desert", false, false, None),
        (IRON_GOLEM, "minecraft:plains", true, false, None),
        (IRON_GOLEM, "minecraft:desert", false, false, None),
    ];
    for (identifier, biome, rains, resists, cause) in cases {
        let name = format!("{identifier} in {biome}, rain {rains}, resistance {resists}");
        let mut a = quiet(3, GameMode::Creative);
        set_biome(&mut a, biome);
        if rains {
            let world = a.world();
            let now = world.resource::<crate::ecs::TickCounter>().current;
            world.insert_resource(WeatherLevels::holding(now, 1.0, 0.0));
        }
        let mob = dummy(&mut a, identifier, GROUND);
        if resists {
            let effect = ActiveEffect::new(0, 10_000);
            crate::entity::effects::give(a.world(), mob, EffectType::FIRE_RESISTANCE, effect);
        }
        a.ticks(3);
        let hurt = a.world().get::<LastHurt>(mob).map(|hurt| hurt.cause);
        assert_eq!(hurt, cause, "{name}");
        // One point a hurt; the hurt timer swallows the next ticks'.
        assert_eq!(lost(&mut a, mob), f32::from(cause.is_some()), "{name}");
    }

    let mut a = quiet(4, GameMode::Creative);
    a.set_block(IVec3::new(0, 64, 0), "minecraft:lava");
    let golem = dummy(&mut a, IRON_GOLEM, GROUND);
    a.ticks(2);
    let hurt = a.world().get::<LastHurt>(golem).map(|hurt| hurt.cause);
    assert_eq!(hurt, Some(ActorDamageCause::Lava));
    assert_eq!(lost(&mut a, golem), 4.0);
}

/// `interact`, `is_sheared`: shears take the snow golem's pumpkin off once,
/// wearing by one.
#[test]
fn a_snow_golem_is_sheared_once_for_its_pumpkin() {
    let mut a = quiet(5, GameMode::Survival);
    let golem = dummy(&mut a, SNOW_GOLEM, GROUND);
    a.move_player(GROUND + DVec3::X * 2.0);
    a.hold("minecraft:shears", 1);
    let sheared = |a: &mut Arena| {
        let flags = a.world().get::<ActorFlags>(golem).unwrap();
        flags.get(actor_flags::SHEARED).unwrap()
    };
    let wear = |a: &mut Arena| {
        let player = a.player;
        let inventory = a.world().get::<MainInventory>(player).unwrap();
        crate::item::enchant::durability_damage(inventory.0.item(0).unwrap())
    };
    assert!(!sheared(&mut a));
    for (drops, worn) in [
        (vec![("minecraft:carved_pumpkin".to_owned(), 1)], 1),
        (vec![], 1),
    ] {
        a.interact(golem);
        apply_pending_definitions(a.world());
        assert_eq!(a.take_drops(), drops);
        assert_eq!(wear(&mut a), worn);
        assert!(sheared(&mut a));
        // Past the row's cooldown of 2.5 seconds.
        a.ticks(51);
        a.take_drops();
    }
}

/// `behavior.nearest_attackable_target`, `behavior.ranged_attack`, `shooter`
/// of the snow golem, and the snowball's `impact_damage`: it throws a snowball
/// at a monster within six blocks every 21 ticks, which hurts a blaze by 3
/// and any other monster by nothing. It ignores a cow, and a ghast for its
/// `cannot_be_attacked`.
#[test]
fn a_snow_golem_pelts_monsters_and_only_hurts_blazes() {
    for (identifier, damage) in [(SKELETON, 0.0), (BLAZE, 3.0)] {
        let mut a = quiet(6, GameMode::Creative);
        let golem = a.adult(SNOW_GOLEM, GROUND);
        settle(&mut a, golem);
        let at = GROUND + DVec3::X * 5.0;
        let monster = dummy(&mut a, identifier, at);
        let (mut known, mut shots, mut losses) = (Vec::new(), Vec::new(), Vec::new());
        let mut before = 0.0;
        for tick in 0..100u32 {
            hold(&mut a, monster, at);
            a.ticks(1);
            shots.extend((new_actors(&mut a, SNOWBALL, &mut known) > 0).then_some(tick));
            let now = lost(&mut a, monster);
            if now > before {
                losses.push(now - before);
            }
            before = now;
        }
        assert_eq!(target(&mut a, golem), Some(monster), "{identifier}");
        assert!(shots.len() >= 3, "{identifier}: shots at {shots:?}");
        assert!(
            shots.windows(2).all(|pair| pair[1] - pair[0] == 21),
            "{identifier}: shots at {shots:?}"
        );
        assert!(
            a.world().get::<LastHurt>(monster).is_some(),
            "{identifier} was never hit"
        );
        assert_eq!(losses.is_empty(), damage == 0.0, "{identifier}: {losses:?}");
        assert!(losses.iter().all(|&loss| loss == damage), "{losses:?}");
    }
    for (identifier, lifted, targeted) in [
        (COW, false, false),
        (GHAST, false, false),
        (GHAST, true, true),
    ] {
        let mut a = quiet(7, GameMode::Creative);
        let golem = a.adult(SNOW_GOLEM, GROUND);
        settle(&mut a, golem);
        let at = GROUND + DVec3::X * 5.0;
        let other = dummy(&mut a, identifier, at);
        if lifted {
            a.world().entity_mut(other).remove::<CannotBeAttacked>();
        }
        for _ in 0..40 {
            hold(&mut a, other, at);
            a.ticks(1);
        }
        assert_eq!(
            target(&mut a, golem).is_some(),
            targeted,
            "{identifier}, component removed: {lifted}"
        );
    }
}

/// `attack`, `behavior.melee_box_attack`, `apply_knockback_rules`: an iron
/// golem walks up to a monster, hits it for 7 to 21 and throws it higher than
/// a plain hit does. It leaves creepers alone.
#[test]
fn an_iron_golem_throws_monsters_up_and_spares_creepers() {
    let mut a = quiet(8, GameMode::Creative);
    let golem = a.adult(IRON_GOLEM, GROUND);
    settle(&mut a, golem);
    let monster = dummy(&mut a, SKELETON, GROUND + DVec3::X * 5.0);
    let (mut hits, mut highest, mut before) = (Vec::new(), SURFACE, 0.0);
    for _ in 0..1200 {
        a.ticks(1);
        let now = lost(&mut a, monster);
        // Landing from that high costs it one or two, as on BDS.
        if now - before > 2.0 {
            hits.push(now - before);
        }
        before = now;
        highest = highest.max(a.feet(monster).y);
        if hits.len() >= 6 {
            break;
        }
    }
    assert_eq!(target(&mut a, golem), Some(monster));
    assert!(hits.len() >= 6, "hits {hits:?}");
    assert!(
        hits.iter().all(|damage| (7.0..=21.0).contains(damage)),
        "{hits:?}"
    );
    assert!(hits.iter().any(|&damage| damage != hits[0]), "{hits:?}");
    // 4.23 blocks up from the ground, as on BDS (`super::measured_golems`).
    assert!(highest > SURFACE + 4.0, "thrown to {highest}");

    let mut a = quiet(9, GameMode::Creative);
    let golem = a.adult(IRON_GOLEM, GROUND);
    settle(&mut a, golem);
    dummy(&mut a, CREEPER, GROUND + DVec3::X * 4.0);
    a.ticks(100);
    assert_eq!(target(&mut a, golem), None, "a creeper");
}

/// `behavior.hurt_by_target`: an iron golem turns on the player who hit it,
/// one a player built (`minecraft:from_player`) does not.
#[test]
fn only_a_golem_no_player_built_turns_on_players() {
    for built in [false, true] {
        let mut a = quiet(10, GameMode::Survival);
        let golem = if built {
            summon(&mut a, IRON_GOLEM, "minecraft:from_player", GROUND, 0.0)
        } else {
            a.adult(IRON_GOLEM, GROUND)
        };
        settle(&mut a, golem);
        a.move_player(GROUND + DVec3::X * 3.0);
        a.ticks(5);
        assert_eq!(target(&mut a, golem), None, "unprovoked");
        let player = a.player;
        combat::player_attack(a.world(), player, golem, &Default::default());
        assert!(lost(&mut a, golem) > 0.0);
        a.ticks(2);
        assert_eq!(
            target(&mut a, golem),
            (!built).then_some(player),
            "built {built}"
        );
    }
}

/// `interact` (`health_amount`, `is_missing_health`): an iron ingot gives a
/// hurt iron golem 25 health and is used up; a whole golem takes none.
#[test]
fn iron_ingots_repair_a_hurt_iron_golem() {
    let mut a = quiet(11, GameMode::Survival);
    let golem = a.adult(IRON_GOLEM, GROUND);
    a.world().entity_mut(golem).remove::<MobBrain>();
    a.world().get_mut::<Health>(golem).unwrap().current = 60.0;
    a.hold("minecraft:iron_ingot", 3);
    a.move_player(GROUND + DVec3::X * 2.0);
    a.ticks(1);
    a.packets();
    for (health, ingots) in [(85.0, 2), (100.0, 1), (100.0, 1)] {
        a.interact(golem);
        assert_eq!(a.world().get::<Health>(golem).unwrap().current, health);
        let player = a.player;
        let inventory = a.world().get::<MainInventory>(player).unwrap();
        assert_eq!(inventory.0.item(0).unwrap().count, ingots);
        // A mob takes one interaction a tick.
        a.ticks(1);
    }
    let repairs = a
        .packets()
        .iter()
        .filter(|packet| {
            matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                if &*sound.sound_event == "irongolem.repair")
        })
        .count();
    assert_eq!(repairs, 2);
}

/// `behavior.target_when_pushed`: with its other target goals gone, an iron
/// golem that a monster keeps touching targets it, but never a cow.
#[test]
fn an_iron_golem_may_target_a_monster_that_pushes_it() {
    for (identifier, targeted) in [(SKELETON, true), (COW, false)] {
        let mut a = quiet(12, GameMode::Creative);
        let golem = a.adult(IRON_GOLEM, GROUND);
        settle(&mut a, golem);
        let mut entity = a.world().entity_mut(golem);
        entity.remove::<(NearestAttackableTargetGoal, HurtByTargetGoal)>();
        assert_eq!(entity.get::<TargetWhenPushedGoal>().unwrap().chance, 0.05);
        let at = GROUND + DVec3::X * 0.9;
        let other = dummy(&mut a, identifier, at);
        let mut took = false;
        for _ in 0..400 {
            hold(&mut a, golem, GROUND);
            hold(&mut a, other, at);
            a.ticks(1);
            took |= target(&mut a, golem) == Some(other);
        }
        assert_eq!(took, targeted, "{identifier}");
    }
}

/// `behavior.move_towards_target`: without its melee goal a golem still
/// closes in on its target.
#[test]
fn an_iron_golem_walks_toward_a_target_it_cannot_fight() {
    for provoked in [true, false] {
        let mut a = quiet(13, GameMode::Creative);
        let golem = a.adult(IRON_GOLEM, GROUND);
        settle(&mut a, golem);
        a.world().entity_mut(golem).remove::<(
            MeleeAttackGoal,
            NearestAttackableTargetGoal,
            HurtByTargetGoal,
        )>();
        let at = GROUND + DVec3::new(14.0, 0.0, 14.0);
        let monster = dummy(&mut a, SKELETON, at);
        a.ticks(1);
        if provoked {
            assert!(provoke(a.world(), golem, monster));
        }
        let mut nearest = f64::MAX;
        for _ in 0..900 {
            a.ticks(1);
            nearest = nearest.min(a.feet(golem).distance(at));
        }
        assert_eq!(nearest < 12.0, provoked, "came within {nearest}");
    }
}

/// `behavior.random_stroll`, `behavior.random_look_around`, `movement.basic`,
/// `navigation.walk`: an idle golem strolls within its goal's range and turns
/// its head between strolls.
#[test]
fn idle_golems_stroll_and_look_around() {
    for identifier in [SNOW_GOLEM, IRON_GOLEM] {
        let mut a = quiet(15, GameMode::Creative);
        a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
        let golem = a.adult(identifier, GROUND);
        let goal = a.world().get::<RandomStrollGoal>(golem).unwrap();
        let range = f64::from(goal.xz_dist);
        let (mut start, mut strolls, mut turned) = (None, 0, 0.0f32);
        for _ in 0..4800 {
            a.ticks(1);
            let feet = a.feet(golem);
            let world = a.world();
            let rotation = *world.get::<Rotation>(golem).unwrap();
            let walking = world.get::<MobBrain>(golem).unwrap().is_navigating();
            match (start, walking) {
                (None, true) => start = Some(feet),
                (Some(from), false) => {
                    let gone = (feet - from).abs();
                    assert!(
                        gone.x <= range + 1.0 && gone.z <= range + 1.0,
                        "{identifier}: from {from} to {feet}"
                    );
                    strolls += 1;
                    start = None;
                }
                (None, false) => {
                    let off = (rotation.head_yaw - rotation.yaw + 540.0).rem_euclid(360.0) - 180.0;
                    turned = turned.max(off.abs());
                }
                _ => {}
            }
            if strolls >= 2 && turned > 5.0 {
                break;
            }
        }
        assert!(strolls >= 2, "{identifier}: only {strolls} strolls");
        assert!(turned > 5.0, "{identifier}: its head never turned");
    }
}

/// `behavior.look_at_player`: with nothing else to do a golem turns its head
/// to a player four blocks east.
#[test]
fn golems_look_at_a_nearby_player() {
    for identifier in [SNOW_GOLEM, IRON_GOLEM] {
        let mut a = quiet(16, GameMode::Creative);
        let golem = a.adult(identifier, GROUND);
        settle(&mut a, golem);
        a.move_player(GROUND + DVec3::X * 4.0);
        // East is yaw -90.
        let looked = (0..2400).any(|_| {
            a.ticks(1);
            let rotation = a.world().get::<Rotation>(golem).unwrap();
            (rotation.head_yaw + 90.0).abs() < 1.0
        });
        assert!(looked, "{identifier}");
    }
}

/// `persistent`: neither golem despawns with every player far away.
#[test]
fn golems_stay_with_no_player_near() {
    for identifier in [SNOW_GOLEM, IRON_GOLEM] {
        let mut a = quiet(14, GameMode::Creative);
        let golem = a.adult(identifier, GROUND);
        a.move_player(DVec3::new(200.5, SURFACE, 0.5));
        a.ticks(5);
        assert!(a.world().get_entity(golem).is_ok(), "{identifier}");
    }
}
