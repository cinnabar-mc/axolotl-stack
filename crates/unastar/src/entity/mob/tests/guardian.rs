//! The guardian and the elder guardian: their summons against the BDS 1.26.51
//! captures, then the beam, the spikes, the curse, their home and their loot
//! through real ticks.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::types::{DataItemEntryPayload, EnumsActorEvent};
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::drowned::pool;
use super::facets::{Arena, SURFACE, floor};
use super::hostile::{assert_add_actor_matches, native};
use crate::entity::components::{
    EffectType, Effects, GameMode, Health, Position, Rotation, Velocity,
};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::effects;
use crate::entity::mob::components::swim::RandomSwimGoal;
use crate::entity::mob::components::{
    AvoidMobTypeGoal, DespawnConfig, GuardianAttackGoal, Home, HomeRange, HomeRestrictionGoal,
    KnockbackPower, LookAtPlayerGoal, NearestAttackableTargetGoal, Pushable, RandomBreachGoal,
    RandomLookAroundGoal,
};
use crate::entity::mob::events::is_family;
use crate::entity::mob::state::{AttackTarget, Dead};
use crate::entity::mob::*;
use crate::entity::xp_orb::XpOrb;
use crate::world::rules::{Difficulty, GameRules};

const GUARDIAN: &str = "minecraft:guardian";
const ELDER: &str = "minecraft:elder_guardian";
/// On the rim of the pool, with a clear view over the water.
const RIM: DVec3 = DVec3::new(2.5, 71.0, 0.5);
/// In the pool (x 3..=19, y 64..=70, z -7..=7), 8 blocks across from the rim.
const AFLOAT: DVec3 = DVec3::new(10.5, 68.0, 0.5);
/// The middle of the pool.
const MIDDLE: DVec3 = DVec3::new(11.5, 66.0, 0.5);
/// On the floor outside the pool, behind its glass.
const ASIDE: DVec3 = DVec3::new(-4.5, SURFACE, 12.5);

/// A pool where nothing spawns by itself, its player at `player`.
fn quiet_pool(seed: u64, mode: GameMode, player: DVec3) -> Arena {
    let mut a = pool(seed, mode, false);
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    a.move_player(player);
    a
}

/// Take away what moves the mob about by itself.
fn calm(a: &mut Arena, mob: Entity) {
    a.world()
        .entity_mut(mob)
        .remove::<(RandomSwimGoal, HomeRestrictionGoal)>();
}

/// A calm `identifier` afloat before a survival player on the rim.
fn facing(seed: u64, identifier: &str, difficulty: Difficulty) -> (Arena, Entity) {
    let mut a = quiet_pool(seed, GameMode::Survival, RIM);
    *a.world().resource_mut::<Difficulty>() = difficulty;
    let mob = a.adult(identifier, AFLOAT);
    calm(&mut a, mob);
    (a, mob)
}

fn health(a: &mut Arena) -> f32 {
    let player = a.player;
    a.world().get::<Health>(player).unwrap().current
}

fn target(a: &mut Arena, mob: Entity) -> Option<Entity> {
    a.world().get::<AttackTarget>(mob).map(|target| target.0)
}

fn flag(a: &mut Arena, mob: Entity, index: u32) -> bool {
    let flags = a.world().get::<ActorFlags>(mob).unwrap();
    flags.get(index).unwrap()
}

fn has<T: Component>(a: &mut Arena, mob: Entity) -> bool {
    a.world().get::<T>(mob).is_some()
}

/// The runtime ids of the `event`s sent since the last look.
fn events(a: &mut Arena, event: EnumsActorEvent) -> Vec<u64> {
    a.packets()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::ActorEventPacket(sent) if sent.event_id == event => {
                Some(sent.target_runtime_id.actor_runtime_id)
            }
            _ => None,
        })
        .collect()
}

/// Whether a beam is heard within `ticks` ticks; stops at the tick it is.
fn hears_beam(a: &mut Arena, ticks: u32) -> bool {
    (0..ticks).any(|_| {
        a.ticks(1);
        !events(a, EnumsActorEvent::GuardianAttackSound).is_empty()
    })
}

/// The spawned mob's `AddActor` equals the native summon's.
#[test]
fn guardian_add_actors_match_the_native_summons() {
    macro_rules! summon {
        ($name:literal) => {
            native(include_bytes!(concat!(
                "../../../../../bds-extractor/captures/1.26.71/operator/summons/",
                $name,
                ".bin"
            )))
        };
    }
    let mut a = floor(1, Difficulty::Easy, GameMode::Creative);
    for (identifier, native) in [
        (GUARDIAN, summon!("guardian")),
        (ELDER, summon!("elder_guardian")),
    ] {
        let mob = a.adult(identifier, DVec3::new(0.5, SURFACE, 0.5));
        assert_add_actor_matches(a.world(), identifier, mob, &native);
        a.world().despawn(mob);
    }
}

// ----- the beam -----

/// `behavior.guardian_attack`, `attack`, `behavior.nearest_attackable_target`:
/// a guardian that sees a player aims at it (`TARGET`), is heard half a second
/// later, and after its beam's four seconds, an elder's three, hurts it once.
/// Then it lets go of the player for a while. The health it takes is
/// the attack damage of the 1.26.70 definitions (6, an elder's 8) plus the magic damage
/// (1, an elder's 3) through the difficulty; not measured on 1.26.71 yet.
#[test]
fn a_beam_is_heard_and_hurts_when_it_has_burnt_long_enough() {
    for (identifier, difficulty, burns, taken) in [
        (GUARDIAN, Difficulty::Easy, 80, 4.5),
        (GUARDIAN, Difficulty::Normal, 80, 7.0),
        (GUARDIAN, Difficulty::Hard, 80, 10.5),
        (ELDER, Difficulty::Easy, 60, 6.5),
        (ELDER, Difficulty::Normal, 60, 11.0),
        (ELDER, Difficulty::Hard, 60, 16.5),
    ] {
        let (mut a, mob) = facing(2, identifier, difficulty);
        let player = a.player;
        assert!(hears_beam(&mut a, 600), "{identifier} never attacked");
        assert_eq!(target(&mut a, mob), Some(player), "{identifier}");
        let metadata = a.world().get::<EntityMetadata>(mob).unwrap();
        let none = EntityMetadata::living_base();
        assert_ne!(
            metadata.get(ids::TARGET),
            none.get(ids::TARGET),
            "{identifier}: no viewer sees the beam"
        );
        assert_eq!(health(&mut a), 20.0, "{identifier}");
        a.ticks(burns - 1);
        assert_eq!(health(&mut a), 20.0, "{identifier} hurt too early");
        a.ticks(1);
        let lost = 20.0 - health(&mut a);
        assert!(
            (lost - taken).abs() < 1.0e-4,
            "{identifier} on {difficulty:?}: {lost}"
        );
        for _ in 0..constants::BEAM_REST_TICKS - 1 {
            a.ticks(1);
            assert_eq!(target(&mut a, mob), None, "{identifier} took no rest");
        }
    }
}

/// A block in the way puts the beam out before it hurts, and while it stands
/// there the guardian does not aim again.
#[test]
fn a_wall_puts_the_beam_out() {
    let (mut a, mob) = facing(3, GUARDIAN, Difficulty::Normal);
    assert!(hears_beam(&mut a, 600));
    a.ticks(20);
    for y in 64..=75 {
        for z in -3..=3 {
            a.set_block(IVec3::new(6, y, z), "minecraft:glass");
        }
    }
    a.ticks(2);
    assert_eq!(target(&mut a, mob), None);
    assert!(!hears_beam(&mut a, 200));
    assert_eq!(health(&mut a), 20.0);
}

/// `min_distance`: a guardian held within three blocks of a player does not
/// attack it, an elder does.
#[test]
fn only_an_elder_burns_who_is_close() {
    for (identifier, attacks) in [(GUARDIAN, false), (ELDER, true)] {
        let (mut a, mob) = facing(4, identifier, Difficulty::Normal);
        let near = DVec3::new(4.5, 69.5, 0.5);
        let heard = (0..400).any(|_| {
            let world = a.world();
            world.get_mut::<Position>(mob).unwrap().0 = near;
            world.get_mut::<Velocity>(mob).unwrap().0 = DVec3::ZERO;
            hears_beam(&mut a, 1)
        });
        assert_eq!(heard, attacks, "{identifier}");
    }
}

/// `target_nearby_sensor`, `timer`, `behavior.avoid_mob_type`: a guardian
/// whose target comes within three blocks swims away from it and turns on it
/// again once it has the room.
#[test]
fn a_guardian_makes_room_and_attacks_again() {
    let (mut a, mob) = facing(5, GUARDIAN, Difficulty::Normal);
    let player = a.player;
    a.world().entity_mut(player).insert(Health::new(10_000.0));
    assert!(hears_beam(&mut a, 600));
    let near = DVec3::new(5.2, 69.5, 0.5);
    a.world().get_mut::<Position>(mob).unwrap().0 = near;
    a.ticks(2);
    assert!(has::<AvoidMobTypeGoal>(&mut a, mob), "it felt no one near");
    let started = near.distance(RIM);
    let made_room = (0..1200).any(|_| {
        a.ticks(1);
        a.feet(mob).distance(RIM) > started + 1.2
    });
    assert!(made_room, "it stayed at {}", a.feet(mob));
    let calmed = (0..200).any(|_| {
        a.ticks(1);
        !has::<AvoidMobTypeGoal>(&mut a, mob)
    });
    assert!(calmed, "it is still on the run");
    assert!(hears_beam(&mut a, 1200), "it never attacked again");
}

/// `is_family` of the targets: squid and axolotls are attacked like players,
/// other mobs are not.
#[test]
fn guardians_attack_squid_and_axolotls_too() {
    for (prey, attacked) in [
        ("minecraft:squid", true),
        ("minecraft:axolotl", true),
        ("minecraft:cod", false),
    ] {
        let mut a = quiet_pool(6, GameMode::Creative, ASIDE);
        let mob = a.adult(GUARDIAN, AFLOAT);
        calm(&mut a, mob);
        let prey_mob = a.adult(prey, AFLOAT + DVec3::X * 5.0);
        a.world().entity_mut(prey_mob).remove::<ai::MobBrain>();
        let aimed = (0..300).any(|_| {
            a.ticks(1);
            target(&mut a, mob) == Some(prey_mob)
        });
        assert_eq!(aimed, attacked, "{prey}");
    }
}

/// The dolphin's `avoid_mob_type`: it flees from both kinds of guardian.
#[test]
fn dolphins_keep_away_from_guardians() {
    for (identifier, flees) in [(GUARDIAN, true), (ELDER, true), (GUARDIAN, false)] {
        let mut a = quiet_pool(18, GameMode::Creative, ASIDE);
        let guardian = a.adult(identifier, DVec3::new(4.5, 66.0, 0.5));
        a.world().entity_mut(guardian).remove::<ai::MobBrain>();
        let start = DVec3::new(7.5, 66.0, 0.5);
        let dolphin = a.adult("minecraft:dolphin", start);
        let mut mob = a.world().entity_mut(dolphin);
        mob.remove::<(RandomSwimGoal, RandomBreachGoal)>();
        if !flees {
            mob.remove::<AvoidMobTypeGoal>();
        }
        let away = (0..600).any(|_| {
            a.ticks(1);
            a.feet(dolphin).distance(start) > 4.0
        });
        assert_eq!(away, flees, "{identifier}");
    }
}

// ----- spikes -----

/// A guardian at rest hurts the hand that hits it by 2, on Hard by 3; one that
/// swims (`MOVING`) does not, nor does one that is shot.
#[test]
fn the_spikes_of_a_resting_guardian_hurt_who_hits_it() {
    for (identifier, difficulty, pricked) in [
        (GUARDIAN, Difficulty::Normal, 2.0),
        (ELDER, Difficulty::Normal, 2.0),
        (GUARDIAN, Difficulty::Hard, 3.0),
    ] {
        let mut a = floor(7, difficulty, GameMode::Survival);
        a.world().resource_mut::<GameRules>().do_mob_spawning = false;
        let feet = DVec3::new(0.5, SURFACE, 0.5);
        let player = a.player;
        a.move_player(feet - DVec3::X * 2.5);
        let mut lost = |moving: bool, shot: bool| {
            let mob = a.adult(identifier, feet);
            let world = a.world();
            world.entity_mut(mob).remove::<ai::MobBrain>();
            ai::set_flag(&mut world.entity_mut(mob), actor_flags::MOVING, moving);
            *world.get_mut::<Health>(player).unwrap() = Health::new(20.0);
            world.entity_mut(player).remove::<combat::HurtTimer>();
            if shot {
                let arrow = combat::Hit {
                    damage: 1.0,
                    cause: ActorDamageCause::Projectile,
                    attacker: Some(player),
                    by_player: true,
                    knockback_from: None,
                    knockback_power: KnockbackPower::DEFAULT,
                };
                assert!(combat::hurt_mob(world, mob, arrow) > 0.0);
            } else {
                combat::player_attack(world, player, mob, &Default::default());
                let full = world.get::<Health>(mob).unwrap();
                assert!(full.current < full.max, "{identifier} was not hit");
            }
            let left = world.get::<Health>(player).unwrap().current;
            world.despawn(mob);
            20.0 - left
        };
        assert_eq!(lost(false, false), pricked, "{identifier}");
        assert_eq!(lost(true, false), 0.0, "{identifier} swims");
        assert_eq!(lost(false, true), 0.0, "{identifier} was shot");
    }
}

/// `movement.sway`, `behavior.random_swim`, `home`: a guardian swims about
/// within its home, showing `MOVING` as long as it goes somewhere.
#[test]
fn guardians_swim_about_near_their_home() {
    for (identifier, slack) in [(GUARDIAN, 1.5), (ELDER, 3.0)] {
        let mut a = quiet_pool(8, GameMode::Creative, ASIDE);
        let mob = a.adult(identifier, MIDDLE);
        assert_eq!(a.world().get::<Home>(mob), Some(&Home(MIDDLE)));
        let home = a.world().get::<HomeRange>(mob).unwrap().clone();
        assert_eq!(home.radius, 16.0, "{identifier}");
        a.world().entity_mut(mob).insert(HomeRange {
            radius: 3.0,
            ..home
        });
        let (mut farthest, mut moved, mut rested) = (0.0f64, false, false);
        for _ in 0..3000 {
            a.ticks(1);
            farthest = farthest.max(a.feet(mob).distance(MIDDLE));
            let moving = flag(&mut a, mob, actor_flags::MOVING);
            assert_eq!(moving, flag(&mut a, mob, actor_flags::SWIMMING));
            moved |= moving;
            rested |= !moving;
        }
        assert!(moved && rested, "{identifier}: {moved} {rested}");
        assert!(
            (1.0..3.0 + slack).contains(&farthest),
            "{identifier}: {farthest}"
        );
    }
}

/// `behavior.move_towards_home_restriction`: one that got out of its home
/// comes back, and without the goal stays away.
#[test]
fn a_guardian_far_from_home_comes_back() {
    for returns in [true, false] {
        let mut a = quiet_pool(9, GameMode::Creative, ASIDE);
        let mob = a.adult(GUARDIAN, DVec3::new(17.5, 66.0, 0.5));
        let world = a.world();
        let mut entity = world.entity_mut(mob);
        entity.remove::<RandomSwimGoal>();
        if !returns {
            entity.remove::<HomeRestrictionGoal>();
        }
        let home = DVec3::new(5.5, 66.0, 0.5);
        entity.insert((
            Home(home),
            HomeRange {
                radius: 4.0,
                blocks: None,
                every_walk: false,
            },
        ));
        a.ticks(1000);
        let away = a.feet(mob).distance(home);
        assert_eq!(away < 5.5, returns, "{away} from home");
    }
}

/// `HomePos`, `minecraft:despawn`: a guardian that was unloaded keeps its home;
/// only the elder never despawns.
#[test]
fn guardians_keep_their_home_and_elders_stay() {
    let mut a = quiet_pool(10, GameMode::Creative, ASIDE);
    for (identifier, despawns) in [(GUARDIAN, true), (ELDER, false)] {
        let mob = a.adult(identifier, MIDDLE);
        assert_eq!(has::<DespawnConfig>(&mut a, mob), despawns, "{identifier}");
        let home = Home(DVec3::new(5.5, 66.0, 0.5));
        let world = a.world();
        world.entity_mut(mob).insert(home);
        let record = persistence::encode_for_tests(world, mob);
        world.despawn(mob);
        let mob = persistence::restore_mob(world, &record).unwrap();
        assert_eq!(world.get::<Home>(mob), Some(&home), "{identifier}");
        assert!(world.get::<GuardianAttackGoal>(mob).is_some());
        assert!(world.get::<NearestAttackableTargetGoal>(mob).is_some());
        assert!(world.get::<Pushable>(mob).is_some());
        world.despawn(mob);
    }
}

// ----- the curse -----

/// The mining fatigue the player has, `(level, ticks left)`.
fn fatigue(a: &mut Arena) -> Option<(u8, u32)> {
    let player = a.player;
    let effects = a.world().get::<Effects>(player)?;
    let active = effects.get(EffectType::MINING_FATIGUE)?;
    Some((active.level, active.duration_ticks))
}

/// An elder guardian curses a survival player through the glass with Mining
/// Fatigue III for five minutes, tells its client once, and again when the
/// player got rid of it. It leaves a creative player alone, and a plain
/// guardian curses no one.
#[test]
fn an_elder_curses_the_players_around_it() {
    for (identifier, mode, curses) in [
        (ELDER, GameMode::Survival, true),
        (ELDER, GameMode::Creative, false),
        (GUARDIAN, GameMode::Survival, false),
    ] {
        let mut a = quiet_pool(11, mode, ASIDE);
        let mob = a.adult(identifier, MIDDLE);
        calm(&mut a, mob);
        a.ticks(25);
        let told = events(&mut a, EnumsActorEvent::GuardianMiningFatigue);
        if !curses {
            assert_eq!((fatigue(&mut a), told), (None, vec![]), "{identifier}");
            continue;
        }
        assert_eq!(told, [1], "about the player itself");
        let (level, left) = fatigue(&mut a).expect("cursed");
        assert_eq!(level, 2);
        assert!((5_970..=6_000).contains(&left), "{left}");
        a.ticks(100);
        assert_eq!(
            events(&mut a, EnumsActorEvent::GuardianMiningFatigue),
            Vec::<u64>::new()
        );
        let player = a.player;
        effects::take(a.world(), player, EffectType::MINING_FATIGUE);
        a.ticks(25);
        assert_eq!(
            events(&mut a, EnumsActorEvent::GuardianMiningFatigue),
            [1],
            "cured, and cursed again"
        );
    }
}

/// The curse reaches 50 blocks, whatever stands between.
#[test]
fn the_curse_reaches_fifty_blocks() {
    for (away, cursed) in [(49.0, true), (51.0, false)] {
        let mut a = quiet_pool(12, GameMode::Survival, MIDDLE + DVec3::Y * away);
        let mob = a.adult(ELDER, MIDDLE);
        calm(&mut a, mob);
        a.ticks(25);
        assert_eq!(fatigue(&mut a).is_some(), cursed, "{away} blocks away");
    }
}

// ----- what they share with other mobs -----

/// `behavior.look_at_player`: each turns its head to a player four blocks
/// away; `behavior.random_look_around` turns it without one.
#[test]
fn guardians_look_at_a_player_and_around() {
    let head_off = |a: &mut Arena, mob: Entity, yaw: f32| {
        let rotation = *a.world().get::<Rotation>(mob).unwrap();
        ((rotation.head_yaw - yaw + 540.0).rem_euclid(360.0) - 180.0).abs()
    };
    for identifier in [GUARDIAN, ELDER] {
        let mut a = quiet_pool(14, GameMode::Creative, MIDDLE + DVec3::X * 4.0);
        let mob = a.adult(identifier, MIDDLE);
        calm(&mut a, mob);
        a.world().entity_mut(mob).remove::<RandomLookAroundGoal>();
        let looked = (0..3000).any(|_| {
            a.ticks(1);
            head_off(&mut a, mob, -90.0) < 5.0
        });
        assert!(looked, "{identifier} never looked at the player");

        let mut a = quiet_pool(15, GameMode::Creative, ASIDE);
        let mob = a.adult(identifier, MIDDLE);
        calm(&mut a, mob);
        a.world().entity_mut(mob).remove::<LookAtPlayerGoal>();
        let looked = (0..3000).any(|_| {
            a.ticks(1);
            head_off(&mut a, mob, 0.0) > 5.0
        });
        assert!(looked, "{identifier} never looked around");
    }
}

/// `type_family`, `ambient_sound_interval`, `pushable_by_entity`, `despawn`,
/// `hurt_on_condition`: their families; they sound different in water; two in
/// one place push apart; far from every player only the elder stays; lava
/// kills both.
#[test]
fn guardians_share_the_common_components() {
    for (identifier, family, stays) in [
        (GUARDIAN, "guardian", false),
        (ELDER, "guardian_elder", true),
    ] {
        let mut a = quiet_pool(16, GameMode::Creative, ASIDE);
        let pair = [MIDDLE, MIDDLE + DVec3::X * 0.2].map(|feet| {
            let mob = a.adult(identifier, feet);
            calm(&mut a, mob);
            mob
        });
        for family in [family, "aquatic", "monster", "mob"] {
            assert!(
                is_family(a.world(), pair[0], family),
                "{identifier}: {family}"
            );
        }
        assert!(!is_family(a.world(), pair[0], "fish"), "{identifier}");
        // It looks for its sound's name that often.
        a.ticks(constants::AMBIENT_NAME_TICKS + 5);
        let metadata = a.world().get::<EntityMetadata>(pair[0]).unwrap();
        let Some(DataItemEntryPayload::DataItemStringPayload(name)) =
            metadata.get(ids::AMBIENT_SOUND_EVENT_NAME)
        else {
            panic!("{identifier} has no ambient sound");
        };
        assert_eq!(name.value.to_string(), "ambient.in.water", "{identifier}");
        let apart = a.feet(pair[0]).distance(a.feet(pair[1]));
        assert!(apart > 0.3, "{identifier}: {apart} apart");
        a.move_player(DVec3::new(300.5, SURFACE, 0.5));
        a.ticks(2);
        for mob in pair {
            assert_eq!(a.world().get_entity(mob).is_ok(), stays, "{identifier}");
        }

        let mut a = floor(17, Difficulty::Normal, GameMode::Creative);
        for x in 0..=2 {
            for z in 0..=2 {
                a.set_block(IVec3::new(x, 64, z), "minecraft:lava");
            }
        }
        let mob = a.adult(identifier, DVec3::new(1.5, SURFACE, 1.5));
        a.world().entity_mut(mob).remove::<ai::MobBrain>();
        let dead = (0..600).any(|_| {
            a.ticks(1);
            let world = a.world();
            world.get_entity(mob).is_err() || world.get::<Dead>(mob).is_some()
        });
        assert!(dead, "{identifier} lived in lava");
    }
}

// ----- loot -----

/// `loot`, `experience_reward`: a guardian drops prismarine, crystals and fish;
/// an elder always a wet sponge too when a player kills it, and at times its
/// armour trim. Each gives 10 experience.
#[test]
fn guardians_drop_prismarine_and_elders_a_sponge() {
    for (identifier, elder) in [(GUARDIAN, false), (ELDER, true)] {
        let mut a = floor(13, Difficulty::Normal, GameMode::Survival);
        a.world().resource_mut::<GameRules>().do_mob_spawning = false;
        let feet = DVec3::new(0.5, SURFACE, 0.5);
        a.move_player(feet - DVec3::X * 2.5);
        let player = a.player;
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..60 {
            let mob = a.adult(identifier, feet);
            let world = a.world();
            world.entity_mut(mob).remove::<ai::MobBrain>();
            world.get_mut::<Health>(mob).unwrap().current = 0.5;
            // Its spikes would kill the player in the end.
            *world.get_mut::<Health>(player).unwrap() = Health::new(20.0);
            combat::player_attack(world, player, mob, &Default::default());
            assert!(world.get::<Dead>(mob).is_some(), "{identifier}");
            let drops = a.take_drops();
            let sponges: u32 = drops
                .iter()
                .filter(|(item, _)| item == "minecraft:wet_sponge")
                .map(|(_, count)| count)
                .sum();
            assert_eq!(sponges, u32::from(elder), "{identifier}: {drops:?}");
            seen.extend(drops.into_iter().map(|(item, _)| item));
            a.ticks(u64::from(constants::DEATH_TICKS) + 1);
            let world = a.world();
            let orbs: Vec<(Entity, u32)> = world
                .query::<(Entity, &XpOrb)>()
                .iter(world)
                .map(|(orb, xp)| (orb, xp.value))
                .collect();
            let experience: u32 = orbs.iter().map(|(_, value)| value).sum();
            assert_eq!(experience, 10, "{identifier}");
            for (orb, _) in orbs {
                world.despawn(orb);
            }
        }
        for item in [
            "minecraft:prismarine_shard",
            "minecraft:prismarine_crystals",
            "minecraft:cod",
        ] {
            assert!(seen.contains(item), "{identifier}: {seen:?}");
        }
        assert_eq!(
            seen.contains("minecraft:tide_armor_trim_smithing_template"),
            elder,
            "{identifier}: {seen:?}"
        );
    }
}

/// `x_max_rotation`: the head goes up or down to the target no faster than that, and
/// gets there.
#[test]
fn a_guardians_head_nods_as_fast_as_its_goal_says() {
    use crate::entity::components::Rotation;
    use crate::entity::mob::components::guardian::GuardianAttackGoal;
    let (mut a, mob) = facing(6, GUARDIAN, Difficulty::Normal);
    let goal = *a.world().get::<GuardianAttackGoal>(mob).unwrap();
    assert!(goal.x_max_rotation > 0.0);
    a.world().entity_mut(mob).insert(GuardianAttackGoal {
        x_max_rotation: 2.0,
        ..goal
    });
    assert!(hears_beam(&mut a, 600), "it never attacked");
    // The beam burns on for 80 ticks.
    let pitch = |a: &mut Arena| a.world().get::<Rotation>(mob).unwrap().pitch;
    a.world().get_mut::<Rotation>(mob).unwrap().pitch = 40.0;
    let mut before = pitch(&mut a);
    for _ in 0..10 {
        a.ticks(1);
        let now = pitch(&mut a);
        assert!((now - before + 2.0).abs() < 1.0e-3, "{before} to {now}");
        before = now;
    }
}
