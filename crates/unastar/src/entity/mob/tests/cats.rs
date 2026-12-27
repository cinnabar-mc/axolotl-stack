//! The cat and the ocelot: shyness, fish, trust, the hunt and kittens,
//! driven through the real item-use path and the scheduled tick. Their
//! native `AddActor`s are compared in [`super::pets`].

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{McpePacketData, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::drowned::summon;
use super::facets::{Arena, SURFACE, block};
use super::pets::{GROUND, WOLF, flag, held_count, tame, target, wait, yard};
use crate::entity::components::{GameMode, Health, Position};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::block_seat::SitOnBlockGoal;
use crate::entity::mob::components::color::color_of;
use crate::entity::mob::components::{
    AvoidMobTypeGoal, BreedableConfig, FollowOwnerGoal, Gait, KnockbackPower, LeapAtTargetGoal,
    MeleeAttackGoal, OcelotAttackGoal, RandomLookAroundGoal, RandomStrollGoal, SittableConfig,
    TameableConfig, TeleportToOwnerGoal, TrustingConfig,
};
use crate::entity::mob::life::pets;
use crate::entity::mob::state::{Dead, InLove};
use crate::entity::mob::*;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::packet_queues::{BlockAction, BlockPacketQueue};
use crate::world::rules::GameRules;

const CAT: &str = "minecraft:cat";
const OCELOT: &str = "minecraft:ocelot";
const COD: &str = "minecraft:cod";

/// An adult without the ocelot's kittens rule and without strolling.
fn adult(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let mob = a.adult(identifier, feet);
    a.world().entity_mut(mob).remove::<(
        RandomStrollGoal,
        crate::entity::mob::components::SpawnEntityConfig,
        crate::entity::mob::components::SpawnEntityTimers,
    )>();
    mob
}

fn hit(cause: ActorDamageCause, damage: f32) -> combat::Hit {
    combat::Hit {
        damage,
        cause,
        attacker: None,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}

/// `tameable`, `sittable`, `health`, `color`, `is_dyeable`, `healable`: cod, which the pack
/// calls `fish`, tames a cat; it has 20 health and a red collar, sits, and
/// cod heals it by 2 once it is hurt.
#[test]
fn cod_tames_and_heals_a_cat() {
    let mut a = yard(40, GameMode::Survival);
    let cat = adult(&mut a, CAT, GROUND);
    let used = tame(&mut a, cat, COD);
    assert!(used < 40, "{used} cod");
    assert!(flag(&mut a, cat, actor_flags::TAMED));
    assert!(flag(&mut a, cat, actor_flags::SITTING));
    let world = a.world();
    assert_eq!(color_of(world, cat), Some(14));
    assert_eq!(world.get::<Health>(cat).unwrap().max, 20.0);
    assert!(world.get::<AvoidMobTypeGoal>(cat).is_none(), "still shy");
    world.get_mut::<Health>(cat).unwrap().current = 15.0;
    a.hold(COD, 1);
    a.interact(cat);
    assert_eq!(held_count(&mut a), 0);
    assert_eq!(a.world().get::<Health>(cat).unwrap().current, 17.0);
    a.hold("minecraft:lime_dye", 1);
    a.interact(cat);
    assert_eq!(held_count(&mut a), 0);
    assert_eq!(color_of(a.world(), cat), Some(5), "a lime collar");
}

/// `behavior.avoid_mob_type`: a wild cat and a wild ocelot run from a player
/// three blocks away; a tamed cat stays.
#[test]
fn wild_cats_and_ocelots_run_from_players() {
    for identifier in [CAT, OCELOT] {
        let mut a = yard(41, GameMode::Survival);
        let shy = adult(&mut a, identifier, GROUND);
        let player = GROUND + DVec3::X * 3.0;
        a.move_player(player);
        wait(&mut a, 400, "it runs away", |a| {
            a.feet(shy).distance(player) > 9.0
        });
    }
    let mut a = yard(41, GameMode::Survival);
    let cat = adult(&mut a, CAT, GROUND);
    tame(&mut a, cat, COD);
    pets::set_sitting(a.world(), cat, false);
    a.ticks(100);
    assert!(a.feet(cat).distance(GROUND) < 1.0, "a tamed cat ran");
}

/// `behavior.tempt`: cod in the hand of a player who stands still wins over
/// the fear, eight blocks away.
#[test]
fn fish_tempts_wild_cats_and_ocelots() {
    for identifier in [CAT, OCELOT] {
        let mut a = yard(42, GameMode::Survival);
        let shy = adult(&mut a, identifier, GROUND);
        let player = GROUND + DVec3::X * 8.0;
        a.hold(COD, 1);
        a.move_player(player);
        wait(&mut a, 600, "it comes for the fish", |a| {
            a.feet(shy).distance(player) < 3.0
        });
    }
}

/// `tempt_sound`: a wild cat is heard as the fish tempts it, and again after its
/// `sound_interval` of up to 100 seconds; the ocelot has none.
#[test]
fn a_tempted_cat_is_heard() {
    for (identifier, sounds) in [(CAT, true), (OCELOT, false)] {
        let mut a = yard(44, GameMode::Survival);
        let shy = adult(&mut a, identifier, GROUND);
        let player = GROUND + DVec3::X * 8.0;
        let heard = |a: &mut Arena| {
            let packets = a.packets();
            let tempted = packets.iter().filter(|packet| {
                matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                    if &*sound.sound_event == "tempt")
            });
            tempted.count()
        };
        a.ticks(40);
        assert_eq!(heard(&mut a), 0, "{identifier}: nobody tempts it");
        a.hold(COD, 1);
        a.move_player(player);
        wait(&mut a, 600, "it comes for the fish", |a| {
            a.feet(shy).distance(player) < 3.0
        });
        let first = heard(&mut a);
        assert_eq!(first > 0, sounds, "{identifier}");
        // BDS's four were heard five times in 700 ticks.
        assert!(first <= 3, "too often: {first}");
    }
}

/// `trusting`: cod makes an ocelot trust players: it no longer avoids them
/// and breeds without an owner, but it is nobody's pet.
#[test]
fn an_ocelot_that_trusts_belongs_to_nobody() {
    let mut a = yard(43, GameMode::Survival);
    let ocelot = adult(&mut a, OCELOT, GROUND);
    assert!(a.world().get::<BreedableConfig>(ocelot).is_none());
    let mut trusts = false;
    for _ in 0..100 {
        a.hold(COD, 2);
        a.interact(ocelot);
        assert_eq!(held_count(&mut a), 1);
        apply_pending_definitions(a.world());
        if a.world().get::<TrustingConfig>(ocelot).is_none() {
            trusts = true;
            break;
        }
    }
    assert!(trusts, "a hundred cod");
    let world = a.world();
    assert!(!pets::is_tamed(world, ocelot));
    assert!(world.get::<AvoidMobTypeGoal>(ocelot).is_none());
    a.interact(ocelot);
    assert!(a.world().get::<InLove>(ocelot).is_some());
    assert!(!flag(&mut a, ocelot, actor_flags::SITTING));
}

/// The authored ranges of `behavior.ocelotattack`: sprint within 4 blocks,
/// creep within 15 and beside the prey, else walk.
#[test]
fn an_ocelot_creeps_up_and_sprints_the_last_blocks() {
    let mut a = yard(44, GameMode::Creative);
    let ocelot = adult(&mut a, OCELOT, GROUND);
    let goal = a.world().get::<OcelotAttackGoal>(ocelot).unwrap().clone();
    let reach = 1.2;
    for (distance, gait) in [
        (0.9, Gait::Sneak),
        (1.3, Gait::Sprint),
        (3.9, Gait::Sprint),
        (4.1, Gait::Sneak),
        (14.9, Gait::Sneak),
        (15.1, Gait::Walk),
    ] {
        assert_eq!(goal.gait(distance, reach), gait, "{distance}");
    }
}

/// `behavior.nearest_attackable_target`, `behavior.ocelotattack`,
/// `attack_damage`: an ocelot stalks a chicken, sneaking and then sprinting,
/// and kills it; so does a wild cat to a rabbit, but not to a chicken.
#[test]
fn cats_and_ocelots_stalk_and_kill_their_prey() {
    for (identifier, prey) in [(OCELOT, "minecraft:chicken"), (CAT, "minecraft:rabbit")] {
        let mut a = yard(45, GameMode::Creative);
        a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
        let hunter = adult(&mut a, identifier, GROUND);
        let prey = a.adult(prey, GROUND + DVec3::X * 7.0);
        a.world().entity_mut(prey).remove::<MobBrain>();
        let (mut sneaked, mut sprinted) = (false, false);
        wait(&mut a, 800, "the hunter kills its prey", |a| {
            sneaked |= flag(a, hunter, actor_flags::SNEAKING);
            sprinted |= flag(a, hunter, actor_flags::SPRINTING);
            a.world().get_entity(prey).is_err() || a.world().get::<Dead>(prey).is_some()
        });
        assert!(
            sneaked && sprinted,
            "{identifier}: sneaked {sneaked}, sprinted {sprinted}"
        );
        wait(&mut a, 40, "the hunt is over", |a| {
            !flag(a, hunter, actor_flags::SNEAKING) && !flag(a, hunter, actor_flags::SPRINTING)
        });
    }

    let mut a = yard(45, GameMode::Creative);
    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    let cat = adult(&mut a, CAT, GROUND);
    a.adult("minecraft:chicken", GROUND + DVec3::X * 4.0);
    a.ticks(60);
    assert_eq!(target(&mut a, cat), None, "cats hunt rabbits only");
}

/// `behavior.leap_at_target`: without its other ways to attack, each hunter
/// leaps at the prey three blocks away, 0.4 blocks along and `yd` up in a tick.
#[test]
fn cats_ocelots_and_wolves_leap_at_their_prey() {
    for (identifier, prey) in [
        (CAT, "minecraft:rabbit"),
        (OCELOT, "minecraft:chicken"),
        (WOLF, "minecraft:sheep"),
    ] {
        let mut a = yard(52, GameMode::Creative);
        a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
        let hunter = adult(&mut a, identifier, GROUND);
        a.world()
            .entity_mut(hunter)
            .remove::<(OcelotAttackGoal, MeleeAttackGoal, RandomLookAroundGoal)>();
        let yd = a.world().get::<LeapAtTargetGoal>(hunter).unwrap().yd;
        let prey = a.adult(prey, GROUND + DVec3::X * 3.0);
        a.world().entity_mut(prey).remove::<MobBrain>();
        let leap = DVec3::new(0.4, f64::from(yd), 0.0);
        let mut before = a.feet(hunter);
        wait(&mut a, 1200, identifier, |a| {
            let step = a.feet(hunter) - before;
            before += step;
            step.distance(leap) < 1.0e-3
        });
        assert_eq!(target(&mut a, hunter), Some(prey), "{identifier}");
    }
}

/// `behavior.teleport_to_owner` of the cat: panicking more than 12 blocks from
/// its owner it is beside it.
#[test]
fn a_panicking_cat_teleports_to_its_owner() {
    for teleports in [true, false] {
        let mut a = yard(53, GameMode::Creative);
        let start = DVec3::new(-10.5, SURFACE, -10.5);
        let cat = adult(&mut a, CAT, start);
        tame(&mut a, cat, COD);
        pets::set_sitting(a.world(), cat, false);
        a.world().entity_mut(cat).remove::<FollowOwnerGoal>();
        if !teleports {
            a.world().entity_mut(cat).remove::<TeleportToOwnerGoal>();
        }
        let owner = DVec3::new(20.5, SURFACE, 20.5);
        a.move_player(owner);
        a.ticks(20);
        assert!(a.feet(cat).distance(owner) > 30.0, "it came unhurt");
        combat::hurt_mob(a.world(), cat, hit(ActorDamageCause::Magic, 1.0));
        let came = (0..80).any(|_| {
            a.ticks(1);
            a.feet(cat).distance(owner) < 8.0
        });
        assert_eq!(came, teleports);
    }
}

/// `behavior.breed`, `offspring` of the ocelot: two that trust and are fed
/// have a kitten.
#[test]
fn two_trusting_ocelots_have_a_kitten() {
    let mut a = yard(54, GameMode::Survival);
    let parents = [0.0, 2.0].map(|z| {
        let ocelot = adult(&mut a, OCELOT, GROUND + DVec3::Z * z);
        let world = a.world();
        let events = &world.get::<MobKind>(ocelot).unwrap().0.events;
        let trust = events.event("minecraft:on_trust").unwrap();
        crate::entity::mob::events::fire_event(world, ocelot, &trust, None).unwrap();
        ocelot
    });
    a.ticks(3);
    for ocelot in parents {
        let feet = a.feet(ocelot);
        a.move_player(feet + DVec3::X * 1.5);
        a.hold(COD, 1);
        a.interact(ocelot);
        assert!(a.world().get::<InLove>(ocelot).is_some());
    }
    let kitten = |a: &mut Arena| -> Option<Entity> {
        let world = a.world();
        let mut query = world.query_filtered::<Entity, With<MobKind>>();
        query.iter(world).find(|mob| !parents.contains(mob))
    };
    wait(&mut a, 590, "a kitten is born", |a| kitten(a).is_some());
    let kitten = kitten(&mut a).unwrap();
    let kind = a
        .world()
        .get::<MobKind>(kitten)
        .unwrap()
        .0
        .identifier
        .clone();
    assert_eq!(&*kind, OCELOT);
    assert!(flag(&mut a, kitten, actor_flags::BABY));
}

/// `behavior.panic`: a player's hit makes a cat or an ocelot run.
#[test]
fn a_hurt_cat_or_ocelot_runs() {
    for identifier in [CAT, OCELOT] {
        let mut a = yard(51, GameMode::Creative);
        a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
        let mob = adult(&mut a, identifier, GROUND);
        a.ticks(5);
        let start = a.feet(mob);
        assert!(start.distance(GROUND) < 0.5, "{identifier} ran unhurt");
        let by_player = combat::Hit {
            attacker: Some(a.player),
            by_player: true,
            ..hit(ActorDamageCause::EntityAttack, 1.0)
        };
        combat::hurt_mob(a.world(), mob, by_player);
        wait(&mut a, 60, "it runs", |a| a.feet(mob).distance(start) > 2.0);
    }
}

/// The ocelot's spawn egg on a block: an ocelot stands there (perhaps with
/// its kittens) and one egg is used.
#[test]
fn an_ocelot_egg_spawns_an_ocelot_on_the_clicked_block() {
    let mut a = yard(52, GameMode::Survival);
    a.move_player(DVec3::new(5.5, SURFACE, 5.5));
    a.hold("minecraft:ocelot_spawn_egg", 2);
    a.ticks(1);
    let egg = crate::item::test_support::stack("minecraft:ocelot_spawn_egg", 2);
    let click = jolyne::valentine::ItemUseInventoryTransaction {
        position: jolyne::valentine::types::BlockPos { x: 7, y: 63, z: 8 },
        face: 1,
        slot: 0,
        item: jolyne::valentine::CerealizerNetworkItemStackDescriptorSerializedData {
            id: i16::try_from(egg.item().unwrap().network_id()).unwrap(),
            stacksize: 2,
            ..Default::default()
        },
        ..Default::default()
    };
    let player = a.player;
    a.world()
        .resource_mut::<BlockPacketQueue>()
        .0
        .push((player, BlockAction::BlockClick(click)));
    a.ticks(1);
    assert_eq!(held_count(&mut a), 1, "one egg used");
    let world = a.world();
    let ocelots: Vec<DVec3> = world
        .query::<(&MobKind, &Position)>()
        .iter(world)
        .filter(|(kind, _)| &*kind.0.identifier == OCELOT)
        .map(|(_, position)| position.0)
        .collect();
    assert!(matches!(ocelots.len(), 1 | 3), "{ocelots:?}");
    let at = DVec3::new(7.5, SURFACE, 8.5);
    assert!(
        ocelots.iter().any(|feet| feet.distance(at) < 0.2),
        "{ocelots:?}"
    );
}

/// The creeper's `behavior.avoid_mob_type` meets a real cat: it backs off.
#[test]
fn a_creeper_runs_from_a_cat() {
    let mut a = yard(46, GameMode::Creative);
    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    let cat = adult(&mut a, CAT, GROUND);
    a.world().entity_mut(cat).remove::<MobBrain>();
    let creeper = a.adult("minecraft:creeper", GROUND + DVec3::X * 4.0);
    a.world().entity_mut(creeper).remove::<RandomStrollGoal>();
    wait(&mut a, 400, "the creeper flees", |a| {
        a.feet(creeper).distance(GROUND) > 8.0
    });
}

/// `damage_sensor`, and the native class's fall multiplier: falls never hurt
/// a cat or an ocelot, anything else does.
#[test]
fn cats_and_ocelots_take_no_fall_damage() {
    for identifier in [CAT, OCELOT] {
        let mut a = yard(47, GameMode::Creative);
        let mob = adult(&mut a, identifier, GROUND);
        assert_eq!(
            combat::hurt_mob(a.world(), mob, hit(ActorDamageCause::Fall, 5.0)),
            0.0
        );
        assert_eq!(
            combat::hurt_mob(a.world(), mob, hit(ActorDamageCause::EntityAttack, 5.0)),
            5.0
        );
    }
}

/// `spawn_entity` with a `random_chance` filter: about one adult ocelot in
/// seven arrives with two kittens, which trust players from birth.
#[test]
fn some_ocelots_arrive_with_two_kittens() {
    let mut a = yard(48, GameMode::Creative);
    a.move_player(DVec3::new(-14.5, SURFACE, -14.5));
    let adults = 60_i32;
    for index in 0..adults {
        let x = f64::from(index % 10) * 2.5;
        let z = f64::from(index / 10) * 2.5;
        let mob = a.adult(OCELOT, GROUND + DVec3::new(x, 0.0, z));
        // Only the rule matters here.
        a.world().entity_mut(mob).remove::<MobBrain>();
    }
    a.ticks(3);
    let world = a.world();
    let mut query = world.query_filtered::<(Entity, &ActorFlags), With<MobKind>>();
    let kittens: Vec<Entity> = query
        .iter(world)
        .filter(|(_, flags)| flags.get(actor_flags::BABY).unwrap())
        .map(|(entity, _)| entity)
        .collect();
    // 60 / 7 pairs: 17 kittens on average.
    assert!(
        kittens.len().is_multiple_of(2) && (2..=50).contains(&kittens.len()),
        "{} kittens",
        kittens.len()
    );
    let pairs = kittens.len();
    for kitten in kittens {
        assert!(world.get::<TrustingConfig>(kitten).is_none());
        assert!(world.get::<BreedableConfig>(kitten).is_some());
    }
    a.ticks(100);
    let world = a.world();
    let total = world
        .query_filtered::<(), With<MobKind>>()
        .iter(world)
        .count();
    assert_eq!(total, adults as usize + pairs, "the rule ran again");
}

/// `behavior.breed` (`allow_sitting`), `offspring`, `variant`: two tamed
/// cats have a kitten of their owner's while they sit beside each other.
#[test]
fn sitting_cats_breed() {
    let mut a = yard(49, GameMode::Survival);
    let player = a.player;
    let parents = [0.0, 0.7].map(|z| {
        let cat = adult(&mut a, CAT, GROUND + DVec3::Z * z);
        tame(&mut a, cat, COD);
        cat
    });
    a.ticks(3);
    for cat in parents {
        a.hold("minecraft:salmon", 1);
        a.interact(cat);
        assert!(a.world().get::<InLove>(cat).is_some());
        assert!(flag(&mut a, cat, actor_flags::SITTING));
    }
    let kitten = |a: &mut Arena| -> Option<Entity> {
        let world = a.world();
        let mut query = world.query_filtered::<Entity, With<MobKind>>();
        query.iter(world).find(|mob| !parents.contains(mob))
    };
    wait(&mut a, 400, "a kitten is born", |a| kitten(a).is_some());
    let kitten = kitten(&mut a).unwrap();
    assert!(flag(&mut a, kitten, actor_flags::BABY));
    assert!(flag(&mut a, kitten, actor_flags::TAMED));
    let world = a.world();
    assert!(pets::owns(world, player, kitten));
    assert!(world.get::<TameableConfig>(kitten).is_none());
    let coat = |mob| {
        crate::entity::mob::components::variant::appearance_id(
            world
                .get::<crate::entity::definition::metadata::EntityMetadata>(mob)
                .unwrap(),
            jolyne::valentine::actor_data_i_ds::VARIANT,
        )
    };
    assert!(parents.map(coat).contains(&coat(kitten)), "a strange coat");
}

/// `ageable`, `scale`: a wild-born cat and ocelot grow up; the adult cat is
/// smaller than the ocelot.
#[test]
fn kittens_grow_up() {
    for (identifier, height) in [(CAT, 0.56), (OCELOT, 0.7)] {
        let mut a = yard(50, GameMode::Creative);
        let kitten = summon(&mut a, identifier, "minecraft:entity_born", GROUND, 0.0);
        assert!(flag(&mut a, kitten, actor_flags::BABY), "{identifier}");
        let grow_tick = a.world().resource::<crate::ecs::TickCounter>().current + 2;
        a.world()
            .entity_mut(kitten)
            .insert(crate::entity::mob::life::ageing::BabyAge::Growing { grow_tick });
        wait(&mut a, 10, "it grows up", |a| {
            !flag(a, kitten, actor_flags::BABY)
        });
        a.ticks(1);
        let body = a
            .world()
            .get::<crate::entity::components::PhysicsBody>(kitten)
            .unwrap();
        assert!(
            (body.height - height).abs() < 1e-6,
            "{identifier}: {body:?}"
        );
    }
}

const SEAT: IVec3 = IVec3::new(4, 64, 0);

/// A yard with `block` at [`SEAT`] and a tamed cat that may go where it likes.
fn yard_with_a_seat(seed: u64, block: u32) -> (Arena, Entity) {
    let mut a = yard(seed, GameMode::Survival);
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    let cat = adult(&mut a, CAT, GROUND);
    tame(&mut a, cat, COD);
    pets::set_sitting(a.world(), cat, false);
    a.set_state(SEAT, block);
    (a, cat)
}

fn on_the_seat(a: &mut Arena, cat: Entity) -> bool {
    let feet = a.feet(cat);
    let cell = feet.floor().as_ivec3();
    (cell.x, cell.z) == (SEAT.x, SEAT.z)
        && feet.y > SURFACE + 0.4
        && flag(a, cat, actor_flags::SITTING)
}

/// `behavior.ocelot_sit_on_block`: a tamed cat jumps onto a chest, a burning
/// furnace and the foot of a bed and sits there; it gets up when the block is
/// gone, and stays sitting when its owner says so.
#[test]
fn a_tamed_cat_sits_on_chests_furnaces_and_beds() {
    for (seed, name) in [
        (53, "minecraft:chest"),
        (54, "minecraft:lit_furnace"),
        // Its default state is a foot.
        (55, "minecraft:bed"),
    ] {
        let (mut a, cat) = yard_with_a_seat(seed, block(name));
        wait(&mut a, 1500, name, |a| on_the_seat(a, cat));
        a.ticks(100);
        assert!(on_the_seat(&mut a, cat), "{name}: it stays");
        assert!(a.world().get::<pets::Sitting>(cat).is_none());
        a.set_block(SEAT, "minecraft:air");
        wait(&mut a, 5, "it gets up", |a| {
            !flag(a, cat, actor_flags::SITTING)
        });
    }

    let (mut a, cat) = yard_with_a_seat(56, block("minecraft:chest"));
    wait(&mut a, 1500, "it sits", |a| on_the_seat(a, cat));
    pets::set_sitting(a.world(), cat, true);
    a.ticks(5);
    assert!(flag(&mut a, cat, actor_flags::SITTING), "its owner's order");
}

/// It leaves alone a chest with a block on top, the head of a bed and a cold
/// furnace; a wild cat has no such goal.
#[test]
fn a_cat_does_not_sit_on_everything() {
    let registry = BlockRegistry::vanilla();
    let bed = registry.get_by_name("minecraft:bed").unwrap();
    let head = bed
        .with_state_value(bed.default_state_id, "head_piece_bit", StateValue::Byte(1))
        .unwrap();
    for (seed, seat, on_top) in [
        (57, block("minecraft:chest"), Some("minecraft:stone")),
        (58, head, None),
        (59, block("minecraft:furnace"), None),
    ] {
        let (mut a, cat) = yard_with_a_seat(seed, seat);
        if let Some(on_top) = on_top {
            a.set_block(SEAT + IVec3::Y, on_top);
        }
        for _ in 0..1000 {
            a.ticks(1);
            assert!(!flag(&mut a, cat, actor_flags::SITTING), "seed {seed}");
        }
    }
    let mut a = yard(60, GameMode::Creative);
    let wild = adult(&mut a, CAT, GROUND);
    assert!(a.world().get::<SitOnBlockGoal>(wild).is_none());
}

/// A cat leaves a seat to the cat that is on it.
#[test]
fn a_second_cat_leaves_a_taken_seat_alone() {
    let (mut a, first) = yard_with_a_seat(61, block("minecraft:chest"));
    wait(&mut a, 1500, "it sits", |a| on_the_seat(a, first));
    let second = adult(&mut a, CAT, GROUND);
    tame(&mut a, second, COD);
    pets::set_sitting(a.world(), second, false);
    // Shorter than any cat stays on a seat.
    for _ in 0..1000 {
        a.ticks(1);
        assert!(on_the_seat(&mut a, first), "it was pushed off");
        let brain = a.world().get::<MobBrain>(second).unwrap();
        assert!(!brain.seeks_a_seat(), "it wants the same seat");
    }
}

/// The pack's ocelot still has the group of the tame ocelots of old
/// (`minecraft:ocelot_tame`), but no event of its definition adds it: whichever
/// one fires, an ocelot is nobody's and does not sit or follow.
#[test]
fn no_event_tames_an_ocelot() {
    let mut a = yard(46, GameMode::Creative);
    let definition = unastar_data::actor_definitions::get(OCELOT).unwrap();
    let events: Vec<&str> = definition.events.keys().map(String::as_str).collect();
    assert!(events.contains(&"minecraft:on_trust"), "{events:?}");
    for event in events {
        let ocelot = adult(&mut a, OCELOT, GROUND);
        super::villager::fire(&mut a, ocelot, event);
        let world = a.world();
        assert!(!pets::is_tamed(world, ocelot), "{event}");
        assert!(world.get::<SittableConfig>(ocelot).is_none(), "{event}");
        assert!(world.get::<FollowOwnerGoal>(ocelot).is_none(), "{event}");
        world.despawn(ocelot);
    }
}
