//! Explosions in a running server, from the primed TNT on: what a player
//! takes and is sent, at every difficulty, from its own TNT and in water,
//! against the BDS tables; how a husk in netherite moves; and the game rules
//! on and off.
//!
//! The player stands at the replay's spot, so a table's positions are
//! shifted by where its player stood.

mod creeper;

use bevy_ecs::prelude::*;
use glam::{DVec2, DVec3, IVec3};
use jolyne::valentine::McpePacketData;
use unastar_data::actor_components::body::ActorDamageCause;

use super::super::id;
use super::{HitRow, Point, table};
use crate::entity::components::{
    GameMode, Health, ItemEntityStack, PlayerInput, Position, Velocity,
};
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::HurtTimer;
use crate::entity::mob::combat::explode::explode_actor;
use crate::entity::mob::constants::KNOCKBACK_HORIZONTAL;
use crate::entity::mob::state::LastHurt;
use crate::entity::player_life::sleep::{Sleeping, sleeping_eye};
use crate::entity::systems::BlockSource;
use crate::server::game::capture_replay::{FEET, Replay, SESSION};
use crate::server::game::explosion::{
    ExplosionRandom, Igniter, PRIMED_TNT, Target, in_water, light_tnt, prime_tnt,
};
use crate::world::rules::{Difficulty, GameRule, GameRules};

/// Health no measured explosion takes (the measured mobs and players had
/// Health Boost).
const HEALTH: f32 = 200.0;
/// The velocity of a player standing still, as its inputs report it.
const RESTING: DVec3 = DVec3::new(0.0, -0.0784, 0.0);

fn server(difficulty: Difficulty) -> Replay {
    let mut h = Replay::with_difficulty(difficulty);
    h.world().insert_resource(ExplosionRandom::seeded(11));
    unhurt(&mut h);
    h
}

/// Put the player at rest and full health, with nothing left to read.
fn unhurt(h: &mut Replay) {
    let player = h.player;
    let world = h.world();
    world
        .entity_mut(player)
        .remove::<(HurtTimer, LastHurt)>()
        .insert(Health {
            current: HEALTH,
            max: HEALTH,
        });
    world.get_mut::<PlayerInput>(player).unwrap().velocity = RESTING;
    let eye = world.get::<Position>(player).unwrap().0;
    if let Some(mut motion) =
        world.get_mut::<crate::entity::player_life::authority::PlayerMotion>(player)
    {
        // Without an earlier push.
        motion.placed(eye);
        motion.body.velocity = RESTING.as_vec3().to_array();
    }
    h.drain();
}

/// Set off a TNT with its feet at `feet`, lit by `igniter`, as its fuse
/// does.
fn set_off(h: &mut Replay, feet: DVec3, igniter: Option<Entity>) {
    let world = h.world();
    let tnt = prime_tnt(world, feet.floor().as_ivec3(), None).expect("a primed TNT");
    world.get_mut::<Position>(tnt).unwrap().0 = feet;
    if let Some(igniter) = igniter {
        world.entity_mut(tnt).insert(Igniter(igniter));
    }
    explode_actor(world, tnt);
    assert!(world.get_entity(tnt).is_err(), "the TNT is gone");
}

/// The health the player lost since [`unhurt`].
fn lost(h: &mut Replay) -> f64 {
    let player = h.player;
    f64::from(HEALTH - h.world().get::<Health>(player).unwrap().current)
}

/// The motions the player was sent since the last read.
fn motions(h: &mut Replay) -> Vec<DVec3> {
    h.drain()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::SetActorMotionPacket(packet)
                if packet.target_runtime_id.actor_runtime_id == SESSION =>
            {
                Some(DVec3::new(
                    f64::from(packet.motion.x),
                    f64::from(packet.motion.y),
                    f64::from(packet.motion.z),
                ))
            }
            _ => None,
        })
        .collect()
}

/// Where `damage` and `motions` differ from BDS's `row`.
fn differs(row: &HitRow, damage: f64, motions: &[DVec3]) -> Option<String> {
    let bds = row
        .damage_events
        .iter()
        .find(|event| event.kind == "player" && event.cause == "entity_explosion")
        .map_or(0.0, |event| event.damage);
    let same = motions.len() == row.player_motions.len()
        && motions
            .iter()
            .zip(&row.player_motions)
            .all(|(ours, theirs)| (*ours - theirs.0).abs().max_element() < 0.001);
    ((damage - bds).abs() > 0.01 || !same).then(|| {
        format!(
            "{:?}: BDS {bds} {:?}, unastar {damage:.4} {motions:?}",
            row.name, row.player_motions
        )
    })
}

/// A player beside a TNT nobody lit takes BDS's damage and is sent BDS's
/// motions at every difficulty: the hurt knockback and then the push, and at
/// peaceful, where it is not hurt, the push alone (`tnt_player.json`).
#[test]
fn players_are_hurt_and_pushed_like_bds_at_every_difficulty() {
    let mut h = server(Difficulty::Easy);
    let mut failures = Vec::new();
    let rows = table::<HitRow>("tnt_player");
    assert_eq!(rows.len(), 14);
    for row in &rows {
        let Point(tnt) = row.tnt.unwrap();
        let theirs = DVec3::new(row.name[0][0].as_f64().unwrap() + 0.5, 0.0, 0.5);
        let level = Difficulty::from_name(row.name[0][1].as_str().unwrap()).unwrap();
        h.world().insert_resource(level);
        unhurt(&mut h);
        set_off(&mut h, tnt - theirs + FEET, None);
        let (damage, motions) = (lost(&mut h), motions(&mut h));
        failures.extend(differs(row, damage, &motions));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A player hurt by the TNT it lit takes BDS's damage, is named as the
/// attacker and is lifted, then pushed (`tnt_lit.json`). A second blast the
/// hurt window swallows is no hurt, so it only pushes.
#[test]
fn a_player_is_lifted_by_its_own_tnt_when_it_hurts() {
    let mut h = server(Difficulty::Easy);
    let player = h.player;
    let mut failures = Vec::new();
    let rows = table::<HitRow>("tnt_lit");
    assert_eq!(rows.len(), 4);
    for row in &rows {
        let Point(tnt) = row.tnt.unwrap();
        let theirs = DVec3::new(2.5, 0.0, 0.5);
        unhurt(&mut h);
        set_off(&mut h, tnt - theirs + FEET, Some(player));
        let (damage, motions) = (lost(&mut h), motions(&mut h));
        failures.extend(differs(row, damage, &motions));
        let hurt = h.world().get::<LastHurt>(player).unwrap();
        assert_eq!(hurt.attacker, Some(player));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));

    unhurt(&mut h);
    set_off(&mut h, FEET - DVec3::X * 2.0, Some(player));
    let damage = lost(&mut h);
    assert!(damage > 30.0);
    assert_eq!(motions(&mut h).len(), 2, "the lift and the push");
    set_off(&mut h, FEET - DVec3::X * 4.0, Some(player));
    assert_eq!(lost(&mut h), damage, "a weaker hit in the hurt window");
    assert_eq!(motions(&mut h).len(), 1, "the push alone");
}

/// A TNT in water (its block, or the water a waterlogged block holds) hurts
/// the player for nothing, still knocking it back and pushing it, and breaks
/// nothing; the same TNT in the dry hurts and breaks (`tnt_water.json`).
#[test]
fn tnt_in_water_hurts_for_nothing_and_breaks_nothing() {
    let tnt = IVec3::new(-3, -60, 0);
    let dirt = tnt + IVec3::Z;
    let feet = tnt.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    for wet in [true, false] {
        let mut h = server(Difficulty::Easy);
        let player = h.player;
        h.set(dirt, "minecraft:dirt");
        if wet {
            h.set(tnt, "minecraft:water");
        }
        h.drain();
        assert_eq!(in_water(h.world(), feet), wet);
        set_off(&mut h, feet, None);
        assert_eq!(h.world().block_at(dirt) == Some(id("dirt")), wet);
        let hurt = h.world().get::<LastHurt>(player).expect("hurt");
        assert_eq!(hurt.cause, ActorDamageCause::EntityExplosion);
        let damage = lost(&mut h);
        if wet {
            assert_eq!(damage, 0.0);
        } else {
            assert!(damage > 20.0, "{damage}");
        }
        let motions = motions(&mut h);
        assert_eq!(motions.len(), 2, "wet {wet}: {motions:?}");
        assert!(motions[0].x > 0.39, "knocked back: {motions:?}");
        assert!(motions[1].x > motions[0].x + 0.3, "pushed: {motions:?}");
    }
    let mut h = server(Difficulty::Easy);
    h.set(tnt, "minecraft:oak_slab");
    assert!(!in_water(h.world(), feet));
    crate::server::game::blocks::store_layer(h.world(), tnt, id("water"));
    assert!(in_water(h.world(), feet));
}

/// A sleeper's `Position` is 0.9 above the bed's floor: taken for a standing
/// player it would be mostly inside the floor and the bed, out of the blast.
#[test]
fn a_sleeper_is_hit_on_its_mattress() {
    let head = FEET.floor().as_ivec3();
    let eyes = sleeping_eye(head);
    let target = Target::sleeper(Entity::PLACEHOLDER, eyes);
    let floor = f64::from(head.y);
    assert!((target.aabb.min.y - (floor + 0.5625)).abs() < 1.0e-9);
    assert!((target.aabb.max.y - (floor + 0.7625)).abs() < 1.0e-9);

    let hurt = |asleep: bool| {
        let mut h = server(Difficulty::Normal);
        h.set(head, "minecraft:bed");
        let player = h.player;
        let world = h.world();
        world.get_mut::<Position>(player).unwrap().0 = eyes;
        if asleep {
            world.entity_mut(player).insert(Sleeping { head, since: 0 });
        }
        let beside = head.as_dvec3() + DVec3::new(2.5, 0.0, 0.5);
        set_off(&mut h, beside, None);
        lost(&mut h)
    };
    let (asleep, standing) = (hurt(true), hurt(false));
    assert!(asleep > standing, "{asleep} asleep, {standing} standing");
}

fn set_rule(h: &mut Replay, rule: GameRule, value: bool) {
    h.world().resource_mut::<GameRules>().set(rule, value);
}

/// `tntExplodes` on: a player, power and an explosion each prime a TNT
/// block. Off: each leaves it standing.
#[test]
fn tnt_stays_while_tnt_explodes_is_off() {
    let tnt = IVec3::new(3, -60, 3);
    let check = |h: &mut Replay, on: bool, by: &str| {
        let world = h.world();
        let stands = world.block_at(tnt) == Some(id("tnt"));
        let primed = world
            .query::<&MobKind>()
            .iter(world)
            .filter(|kind| kind.0.actor_type == Some(PRIMED_TNT))
            .count();
        assert_eq!((stands, primed), (!on, usize::from(on)), "{by}, rule {on}");
    };
    for on in [true, false] {
        let mut h = server(Difficulty::Easy);
        let player = h.player;
        set_rule(&mut h, GameRule::TntExplodes, on);
        h.set(tnt, "minecraft:tnt");
        assert_eq!(light_tnt(h.world(), tnt, player), on);
        check(&mut h, on, "a player");

        let mut h = server(Difficulty::Easy);
        set_rule(&mut h, GameRule::TntExplodes, on);
        h.set(tnt, "minecraft:tnt");
        for _ in 0..4 {
            h.tick();
        }
        h.set(tnt + IVec3::X, "minecraft:redstone_block");
        for _ in 0..10 {
            h.tick();
        }
        check(&mut h, on, "power");

        let mut h = server(Difficulty::Easy);
        set_rule(&mut h, GameRule::TntExplodes, on);
        h.set(tnt, "minecraft:tnt");
        set_off(&mut h, tnt.as_dvec3() + DVec3::new(-1.5, 0.0, 0.5), None);
        check(&mut h, on, "an explosion");
    }
}

/// `tntExplosionDropDecay` off: a TNT drops every dirt block it breaks. On:
/// about one in four, its power (BDS: 879 of 3453, `tnt_decay.json`).
#[test]
fn drops_decay_only_while_the_rule_is_on() {
    for decays in [false, true] {
        let mut h = server(Difficulty::Easy);
        set_rule(&mut h, GameRule::TntExplosionDropDecay, decays);
        let player = h.player;
        // Out of the way of the blast in its middle.
        *h.world().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
        let middle = IVec3::new(0, -58, 0);
        let mut cube = Vec::new();
        for x in -3..=3 {
            for y in -60..=-56 {
                for z in -3..=3 {
                    let pos = IVec3::new(x, y, z);
                    if pos != middle {
                        h.set(pos, "minecraft:dirt");
                        cube.push(pos);
                    }
                }
            }
        }
        h.set(middle, "minecraft:air");
        set_off(&mut h, middle.as_dvec3() + DVec3::new(0.5, 0.0, 0.5), None);
        let world = h.world();
        let dirt = Some(id("dirt"));
        let broken = cube
            .iter()
            .filter(|pos| world.block_at(**pos) != dirt)
            .count();
        assert!(broken > 60, "{broken}");
        let dropped: u32 = world
            .query::<&ItemEntityStack>()
            .iter(world)
            .filter(|stack| stack.0.item_id() == "minecraft:dirt")
            .map(|stack| u32::from(stack.0.count))
            .sum();
        if decays {
            let expected = broken as f64 / 4.0;
            let spread = (expected * 0.75).sqrt();
            assert!(
                (f64::from(dropped) - expected).abs() < 4.0 * spread,
                "{dropped} of {broken}"
            );
        } else {
            assert_eq!(dropped as usize, broken);
        }
    }
}

/// A husk in 0, 2 or 4 pieces of netherite is hurt by a TNT and moves off it
/// as BDS's was (`tnt_knock.json`): its own 2 armour points and the pieces'
/// reduce the damage, at most 20 points in all (within 0.01), and each piece takes 0.1 off the hurt knockback and off
/// the push, over the spawn bonus the husk rolled, which is what is left of
/// the resistance BDS's knockback shows.
#[test]
fn worn_netherite_resists_an_explosion_like_bds() {
    use crate::entity::mob::attributes::KnockbackResistance;
    use crate::entity::mob::constants::ZOMBIE_KNOCKBACK_RESISTANCE_BONUS;
    use crate::entity::mob::gear::{GearSlot, MobEquipment};
    use crate::entity::mob::{SpawnCause, spawn_mob};
    use crate::item::test_support::stack;

    const NETHERITE: [&str; 4] = [
        "minecraft:netherite_helmet",
        "minecraft:netherite_chestplate",
        "minecraft:netherite_leggings",
        "minecraft:netherite_boots",
    ];
    let mut h = server(Difficulty::Easy);
    let player = h.player;
    *h.world().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
    // The husk stands at (3.5, 0, 0.5) in BDS's cell.
    let shift = FEET - DVec3::new(0.5, 0.0, 0.5);
    let mut worn = Vec::new();
    for row in table::<HitRow>("tnt_knock") {
        if row.name[0][0] != "husk" {
            continue;
        }
        let pieces = row.name[0][2].as_u64().unwrap() as usize;
        let Point(tnt) = row.tnt.unwrap();
        let theirs = row.targets.iter().find(|t| t.kind == "husk").unwrap();
        let Point(knock) = row
            .knockbacks
            .iter()
            .find(|k| k.kind == "husk")
            .unwrap()
            .knockback;
        let resisted = 1.0 - DVec2::new(knock.x, knock.z).length() / KNOCKBACK_HORIZONTAL;
        let bonus = resisted - 0.1 * pieces as f64;
        assert!(
            (-0.001..ZOMBIE_KNOCKBACK_RESISTANCE_BONUS + 0.001).contains(&bonus),
            "{:?}: a bonus of {bonus:.4}",
            row.name
        );

        let world = h.world();
        let feet = theirs.feet.0 + shift;
        // Without its spawn event, which may make it a baby.
        let husk =
            spawn_mob(world, "minecraft:husk", feet, 0.0, SpawnCause::Event).expect("a husk");
        let mut equipment = MobEquipment::default();
        for (slot, item) in GearSlot::ARMOUR.into_iter().zip(NETHERITE).take(pieces) {
            equipment.set(slot, stack(item, 1), false);
        }
        world.entity_mut(husk).insert((
            equipment,
            KnockbackResistance {
                spawn_bonus: Some(bonus as f32),
                ..KnockbackResistance::NONE
            },
            Health {
                current: HEALTH,
                max: HEALTH,
            },
            Velocity(RESTING),
        ));
        set_off(&mut h, tnt + shift, None);
        let world = h.world();
        let ours = world.get::<Velocity>(husk).unwrap().0;
        let Point(moved) = theirs.moved.unwrap();
        assert!(
            (ours - moved).abs().max_element() < 0.002,
            "{:?}: BDS moves {moved}, unastar {ours}",
            row.name
        );
        let lost = f64::from(HEALTH - world.get::<Health>(husk).unwrap().current);
        let event = row.damage_events.iter().find(|e| e.kind == "husk").unwrap();
        assert!(
            (lost - event.damage).abs() < 0.01,
            "{:?}: BDS deals {}, unastar {lost}",
            row.name,
            event.damage
        );
        world.despawn(husk);
        worn.push(pieces);
    }
    worn.sort_unstable();
    assert_eq!(worn, [0, 0, 2, 2, 4, 4]);
}
