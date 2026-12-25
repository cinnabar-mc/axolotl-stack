//! The parrot: its native `AddActor`, tagging along with other mobs, taming,
//! its owner's shoulders, cookies, dancing and imitating. No capture shows one
//! do any of it; the rules are in `mob::ai::follow_mob`,
//! `entity::riding::shoulders` and `mob::life::{dancing, imitation}`.

use bevy_ecs::prelude::*;
use bevy_ecs::system::RunSystemOnce;
use glam::{DVec3, IVec3};
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, floor};
use super::hostile::{assert_add_actor_matches, native};
use super::pets::{GROUND, flag, held_count, tame, wait, yard};
use super::raiders::hit;
use crate::entity::components::{FallDistance, GameMode, Health, Position, Rotation};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{FollowOwnerGoal, LookAtPlayerGoal, RandomFlyGoal};
use crate::entity::mob::life::{imitation, pets as owners};
use crate::entity::mob::persistence::{encode_for_tests, restore_mob};
use crate::entity::mob::state::Dead;
use crate::entity::mob::*;
use crate::entity::player_life::PlayerRules;
use crate::entity::player_life::environment::PlayerFall;
use crate::entity::riding::{mount_of, riders_of};
use crate::server::game::jukebox;
use crate::world::rules::Difficulty;

const PARROT: &str = "minecraft:parrot";
const SEEDS: &str = "minecraft:wheat_seeds";
/// The shoulders of a player that faces ahead, from its eyes: left, then right.
const SHOULDERS: [DVec3; 2] = [DVec3::new(0.4, -0.2, -0.1), DVec3::new(-0.4, -0.2, -0.1)];

/// A yard whose player has the shoulders every joined player has.
fn perch(seed: u64) -> Arena {
    let mut a = yard(seed, GameMode::Survival);
    let player = a.player;
    let world = a.world();
    let shoulders = world.resource::<PlayerRules>().shoulders.clone();
    world.entity_mut(player).insert(shoulders);
    a
}

/// A parrot that only flies when it has a reason to.
fn calm(a: &mut Arena, feet: DVec3) -> Entity {
    let parrot = a.adult(PARROT, feet);
    a.world().entity_mut(parrot).remove::<RandomFlyGoal>();
    parrot
}

/// A tamed parrot of the player's that stands.
fn pet(a: &mut Arena, feet: DVec3) -> Entity {
    let parrot = calm(a, feet);
    tame(a, parrot, SEEDS);
    assert!(flag(a, parrot, actor_flags::SITTING), "it sits down first");
    a.ticks(2);
    owners::set_sitting(a.world(), parrot, false);
    parrot
}

fn perched(a: &mut Arena, parrot: Entity) -> bool {
    let player = a.player;
    mount_of(a.world(), parrot) == Some(player)
}

fn eye(a: &mut Arena) -> DVec3 {
    let player = a.player;
    a.world().get::<Position>(player).unwrap().0
}

fn fall(a: &mut Arena, distance: f64) {
    let player = a.player;
    let fall = FallDistance {
        distance,
        landed: None,
    };
    a.world().entity_mut(player).insert(PlayerFall {
        fall,
        ..PlayerFall::default()
    });
}

fn sounds(a: &mut Arena, name: &str) -> usize {
    a.packets()
        .iter()
        .filter(|packet| {
            matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                if sound.sound_event.contains(name))
        })
        .count()
}

/// Every flag, attribute and actor data entry of the summon is BDS's: it has
/// gravity, is marked as a flyer and shows its colour.
#[test]
fn a_parrots_add_actor_matches_the_native_summon() {
    let native = native(
        &include_bytes!(
            "../../../../../bds-extractor/captures/1.26.51/operator/summons/parrot.bin"
        )[..],
    );
    let mut a = floor(701, Difficulty::Easy, GameMode::Creative);
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    // One in five spawns is of the summoned one's colour.
    let parrot = loop {
        let parrot = a.adult(PARROT, feet);
        let metadata = a.world().get::<EntityMetadata>(parrot).unwrap();
        if appearance_id(metadata, ids::VARIANT) == Some(2) {
            break parrot;
        }
        a.world().despawn(parrot);
    };
    assert_add_actor_matches(a.world(), PARROT, parrot, &native);
}

/// `behavior.follow_mob`: a wild parrot flies after a cow and stops beside it;
/// it does not follow a player, nor another parrot.
#[test]
fn a_wild_parrot_tags_along_with_a_cow() {
    let mut a = yard(702, GameMode::Creative);
    let start = GROUND - DVec3::X * 8.0;
    let parrot = calm(&mut a, start);
    let other = calm(&mut a, GROUND + DVec3::Z * 6.0);
    a.world().entity_mut(other).remove::<MobBrain>();
    a.ticks(120);
    assert!(a.feet(parrot).distance(start) < 1.0, "nobody to follow");

    let cow = a.adult("minecraft:cow", GROUND);
    a.world().entity_mut(cow).remove::<MobBrain>();
    wait(&mut a, 300, "it comes to the cow", |a| {
        a.feet(parrot).distance(GROUND) < 3.5
    });
}

/// `tameable`, `healable`, `sittable`: seeds tame a parrot and it sits down; a
/// cookie poisons it to death.
#[test]
fn seeds_tame_a_parrot_and_a_cookie_kills_it() {
    let mut a = yard(703, GameMode::Survival);
    let player = a.player;
    let parrot = pet(&mut a, GROUND);
    assert!(owners::owns(a.world(), player, parrot));
    assert!(flag(&mut a, parrot, actor_flags::TAMED));
    owners::set_sitting(a.world(), parrot, true);

    a.hold("minecraft:cookie", 2);
    a.interact(parrot);
    assert_eq!(held_count(&mut a), 1, "it eats one, at full health too");
    // Six health, one of them every 25 ticks.
    wait(&mut a, 160, "it dies", |a| {
        a.world().get_entity(parrot).is_err() || a.world().get::<Dead>(parrot).is_some()
    });
}

/// `behavior.follow_owner`, `behavior.stay_while_sitting`, `sittable`: a
/// standing parrot flies after its owner, one told to sit stays.
#[test]
fn a_tame_parrot_keeps_up_unless_it_sits() {
    let mut a = yard(710, GameMode::Survival);
    let parrot = pet(&mut a, GROUND);
    let owner = GROUND + DVec3::X * 9.0;
    a.move_player(owner);
    wait(&mut a, 300, "it comes along", |a| {
        a.feet(parrot).distance(owner) < 3.0
    });
    a.hold("minecraft:dirt", 1);
    a.interact(parrot);
    assert!(flag(&mut a, parrot, actor_flags::SITTING), "told to sit");
    a.ticks(20);
    let seat = a.feet(parrot);
    a.move_player(GROUND);
    a.ticks(200);
    assert!(a.feet(parrot).distance(seat) < 0.5, "it stays");
}

/// `behavior.panic`, `behavior.teleport_to_owner`: a hurt parrot flees, and one
/// that panics far from its owner teleports to it.
#[test]
fn a_hurt_parrot_flees_or_teleports_to_its_owner() {
    let hurt = |a: &mut Arena, parrot| {
        let hit = hit(1.0, ActorDamageCause::EntityAttack, None);
        assert_eq!(combat::hurt_mob(a.world(), parrot, hit), 1.0);
    };
    let mut a = yard(711, GameMode::Creative);
    let wild = calm(&mut a, GROUND);
    a.ticks(40);
    assert!(a.feet(wild).distance(GROUND) < 1.0);
    hurt(&mut a, wild);
    wait(&mut a, 100, "it flees", |a| {
        a.feet(wild).distance(GROUND) > 2.0
    });

    let mut a = yard(712, GameMode::Survival);
    let start = GROUND - DVec3::X * 10.0;
    let tame = pet(&mut a, start);
    a.world().entity_mut(tame).remove::<FollowOwnerGoal>();
    let owner = GROUND + DVec3::X * 10.0;
    a.move_player(owner);
    a.ticks(60);
    assert!(a.feet(tame).distance(owner) > 12.0, "no reason to teleport");
    hurt(&mut a, tame);
    wait(&mut a, 40, "it teleports", |a| {
        a.feet(tame).distance(owner) < 8.0
    });
}

/// A saved parrot keeps its colour, its owner and that it sits.
#[test]
fn a_saved_parrot_keeps_its_colour_and_its_owner() {
    let mut a = yard(713, GameMode::Survival);
    let player = a.player;
    let parrot = pet(&mut a, GROUND);
    owners::set_sitting(a.world(), parrot, true);
    let colour = |a: &mut Arena, parrot| {
        let metadata = a.world().get::<EntityMetadata>(parrot).unwrap();
        appearance_id(metadata, ids::VARIANT)
    };
    let wears = colour(&mut a, parrot);
    let nbt = encode_for_tests(a.world(), parrot);
    a.world().despawn(parrot);
    let restored = restore_mob(a.world(), &nbt).unwrap();
    a.ticks(1);
    assert_eq!(colour(&mut a, restored), wears);
    assert!(owners::owns(a.world(), player, restored));
    assert!(flag(&mut a, restored, actor_flags::SITTING));
}

/// `behavior.find_mount` and the player's `rideable`: standing parrots fly to
/// their owner's shoulders, the first to the left one, and go where it goes. A
/// sitting one stays, a third finds no place, and a stranger gets none.
#[test]
fn parrots_sit_on_their_owners_shoulders() {
    let mut a = perch(704);
    let player = a.player;
    let first = pet(&mut a, GROUND - DVec3::X * 4.0);
    wait(&mut a, 400, "the first is up", |a| perched(a, first));
    let second = pet(&mut a, GROUND - DVec3::X * 4.0);
    a.move_player(GROUND + DVec3::X * 4.0);
    wait(&mut a, 400, "the second is up", |a| perched(a, second));
    assert_eq!(riders_of(a.world(), player), [first, second]);
    let third = pet(&mut a, GROUND - DVec3::X * 4.0);
    let sitting = pet(&mut a, GROUND - DVec3::X * 4.0);
    owners::set_sitting(a.world(), sitting, true);

    a.move_player(GROUND + DVec3::X * 4.0);
    a.world().entity_mut(player).insert(Rotation::new(0.0, 0.0));
    a.ticks(200);
    assert!(!perched(&mut a, third) && !perched(&mut a, sitting));
    let eye = eye(&mut a);
    for (parrot, shoulder) in [first, second].into_iter().zip(SHOULDERS) {
        let at = a.feet(parrot);
        assert!(at.distance(eye + shoulder) < 1.0e-6, "{at}, eyes at {eye}");
        assert!(flag(&mut a, parrot, actor_flags::RIDING));
        // `entity_sensor`: it does not look at whom it sits on.
        assert!(a.world().get::<LookAtPlayerGoal>(parrot).is_none());
    }

    // The next player along owns none of them.
    let world = a.world();
    let id = crate::entity::components::PlayerUuid(uuid::Uuid::from_u128(0x3333));
    world.entity_mut(player).insert(id);
    fall(&mut a, 2.0);
    a.ticks(2);
    fall(&mut a, 0.0);
    a.ticks(400);
    assert!(riders_of(a.world(), player).is_empty());
}

/// A parrot holds on for a second, then a fall of its owner shakes it off
/// beside it. For three seconds it is not pulled up again by an owner who walks
/// into it (`pull_in_entities`), then it is.
#[test]
fn a_falling_owner_loses_its_parrot() {
    let mut a = perch(705);
    let player = a.player;
    let parrot = pet(&mut a, GROUND);
    a.world().entity_mut(parrot).remove::<MobBrain>();
    let feet = a.feet(parrot);
    a.move_player(feet);
    wait(&mut a, 5, "it is pulled up", |a| perched(a, parrot));
    fall(&mut a, 0.6);
    a.ticks(15);
    assert!(perched(&mut a, parrot), "it holds on");
    a.ticks(8);
    assert!(!perched(&mut a, parrot), "it let go");
    let gap = a.feet(parrot).distance(feet);
    assert!(gap < 2.0, "{gap} blocks away");

    fall(&mut a, 0.0);
    let feet = a.feet(parrot);
    a.move_player(feet);
    a.ticks(40);
    assert!(!perched(&mut a, parrot), "it is left alone");
    assert!(a.world().get::<LookAtPlayerGoal>(parrot).is_some());
    // They push each other apart meanwhile.
    wait(&mut a, 40, "it is pulled up again", |a| {
        perched(a, parrot) || {
            let feet = a.feet(parrot);
            a.move_player(feet);
            false
        }
    });

    // Nothing but the void hurts it there, and it takes no cookie.
    let harm = |a: &mut Arena, cause| combat::hurt_mob(a.world(), parrot, hit(1.0, cause, None));
    assert_eq!(harm(&mut a, ActorDamageCause::EntityAttack), 0.0);
    a.hold("minecraft:cookie", 1);
    a.interact(parrot);
    assert_eq!(held_count(&mut a), 1);
    assert_eq!(harm(&mut a, ActorDamageCause::Void), 1.0);

    // Its owner dies: it stays.
    a.world().entity_mut(player).insert(Dead);
    a.ticks(25);
    assert!(!perched(&mut a, parrot));
    assert!(a.world().get::<Health>(parrot).is_some());
}

/// A parrot dances to a disc put in within three blocks of it. One that comes
/// near later does not, and one that leaves stops.
#[test]
fn parrots_dance_from_the_start_or_not_at_all() {
    let mut a = yard(706, GameMode::Survival);
    let player = a.player;
    let block = IVec3::new(4, 64, 0);
    let place = |x: f64| DVec3::new(4.5 + x, SURFACE, 0.5);
    let [near, late] = [2.0, 8.0].map(|x| {
        let parrot = calm(&mut a, place(x));
        a.world().entity_mut(parrot).remove::<MobBrain>();
        parrot
    });
    a.set_block(block, "minecraft:jukebox");
    a.hold("minecraft:music_disc_11", 1);
    assert!(jukebox::use_jukebox(a.world(), player, block, 1));
    a.ticks(3);
    let dances = |a: &mut Arena, parrot| flag(a, parrot, actor_flags::DANCING);
    assert!(dances(&mut a, near) && !dances(&mut a, late));
    a.world().get_mut::<Position>(late).unwrap().0 = place(-2.0);
    a.ticks(3);
    assert!(!dances(&mut a, late), "it missed the start");
    a.world().get_mut::<Position>(near).unwrap().0 = place(6.0);
    a.ticks(3);
    assert!(!dances(&mut a, near), "it is too far away");
}

/// A parrot near a creeper sometimes sounds like one, and never like the cow
/// beside it.
#[test]
fn a_parrot_imitates_a_creeper() {
    let mut a = floor(707, Difficulty::Normal, GameMode::Creative);
    a.adult(PARROT, GROUND);
    let creeper = a.adult("minecraft:creeper", GROUND + DVec3::X * 12.0);
    a.adult("minecraft:cow", GROUND + DVec3::X * 2.0);
    let listen = |a: &mut Arena| {
        a.packets();
        for _ in 0..12_000 {
            a.world().run_system_once(imitation::imitate).unwrap();
        }
    };
    listen(&mut a);
    let heard = sounds(&mut a, "imitate.creeper");
    assert!((4..=40).contains(&heard), "{heard} times");
    a.world().despawn(creeper);
    listen(&mut a);
    assert_eq!(sounds(&mut a, "imitate."), 0);
}

/// `behavior.float`, `physics`: a parrot in water comes up, and one dropped in
/// the air comes down unhurt.
#[test]
fn a_parrot_floats_and_lands_softly() {
    let mut a = super::drowned::pool(708, GameMode::Creative, false);
    let parrot = calm(&mut a, DVec3::new(11.5, 65.0, 0.5));
    wait(&mut a, 200, "it comes up", |a| a.feet(parrot).y > 69.5);

    let mut a = yard(709, GameMode::Creative);
    let parrot = calm(&mut a, GROUND + DVec3::new(-4.0, 12.0, 0.0));
    wait(&mut a, 400, "it lands", |a| {
        a.feet(parrot).y - SURFACE < 0.01
    });
    a.ticks(2);
    let health = a.world().get::<Health>(parrot).unwrap();
    assert_eq!(health.current, health.max);
}
