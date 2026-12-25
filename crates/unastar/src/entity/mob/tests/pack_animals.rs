//! What the camels and llamas do besides carrying a rider: sitting down,
//! dashing and walking in a caravan, with the values of their vanilla
//! definitions, through the server's ticks.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{McpePacketData, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_data::actor_components::{ComponentBody, body, decode};

use super::facets::{Arena, SURFACE, block};
use super::rabbit::field;
use crate::entity::components::{GameMode, Position, Rotation, Velocity};
use crate::entity::definition::components::MovementConfig;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::ai::MobBrain;
use crate::entity::mob::ai::caravan::{CaravanHead, InCaravan};
use crate::entity::mob::components::{
    DashConfig, FollowCaravanGoal, KnockbackPower, LookAroundAndSitGoal, RandomLookAroundGoal,
    RandomStrollGoal, caravan, dash as dash_component, sit,
};
use crate::entity::mob::leash::{Leashed, attach, release};
use crate::entity::mob::*;
use crate::entity::riding::dash::dash;

const COW: &str = "minecraft:cow";
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);

/// The `B` that `actor` authors in its component group `group`, or in its
/// base, with `family` in place of the actor's own.
fn authored<B: ComponentBody>(actor: &str, group: Option<&str>, family: &str) -> B {
    let definition = unastar_data::actor_definitions::get(actor).unwrap();
    let components = match group {
        Some(group) => &definition.component_groups[group],
        None => &definition.components,
    };
    let own = format!("\"{}\"", actor.trim_start_matches("minecraft:"));
    let text = components[B::COMPONENT.name()].to_string();
    let text = text.replace(&own, &format!("\"{family}\""));
    decode(&serde_json::from_str(&text).unwrap()).unwrap()
}

/// An adult that does not wander.
fn calm(a: &mut Arena, identifier: &str, feet: DVec3) -> Entity {
    let mob = a.adult(identifier, feet);
    a.world()
        .entity_mut(mob)
        .remove::<(RandomStrollGoal, RandomLookAroundGoal)>();
    mob
}

fn flag(a: &mut Arena, mob: Entity, index: u32) -> bool {
    let flags = a.world().get::<ActorFlags>(mob).unwrap();
    flags.get(index).unwrap()
}

fn sits(a: &mut Arena, mob: Entity) -> bool {
    flag(a, mob, actor_flags::SITTING)
}

/// The camel's sitting goal, which starts whenever it may.
fn eager_to_sit() -> LookAroundAndSitGoal {
    let goal = sit::compile(authored("minecraft:camel", None, "camel"));
    assert_eq!(goal.looks, (2, 5));
    assert_eq!(goal.look_ticks, (80, 100));
    LookAroundAndSitGoal {
        probability: 1.0,
        ..goal
    }
}

/// `behavior.random_look_around_and_sit`: it sits for 2 to 5 looks of 80 to
/// 100 ticks within 30 degrees, without moving, and not again for 5 seconds.
#[test]
fn a_sitting_mob_looks_about_and_stands_up_again() {
    let mut a = field(60, GameMode::Creative, 1, |_| None);
    let mob = calm(&mut a, COW, GROUND);
    a.world().entity_mut(mob).insert(eager_to_sit());
    a.ticks(4);
    assert!(sits(&mut a, mob));
    let start = *a.world().get::<Rotation>(mob).unwrap();
    let mut heads = Vec::new();
    let mut sat = 4;
    while sits(&mut a, mob) {
        a.ticks(1);
        sat += 1;
        assert!(sat <= 510, "it never stands up");
        assert_eq!(a.feet(mob), GROUND);
        let rotation = *a.world().get::<Rotation>(mob).unwrap();
        assert_eq!(rotation.yaw, start.yaw);
        let off = (rotation.head_yaw - rotation.yaw + 540.0).rem_euclid(360.0) - 180.0;
        assert!(off.abs() <= 30.0 + 1.0e-3, "{off}");
        if heads.last() != Some(&rotation.head_yaw) {
            heads.push(rotation.head_yaw);
        }
    }
    assert!(sat >= 160, "sat for {sat} ticks");
    assert!(heads.len() > 1, "it only stared");
    a.ticks(95);
    assert!(!sits(&mut a, mob), "down again at once");
    a.ticks(15);
    assert!(sits(&mut a, mob));
}

/// A hurt mob gets up to run.
#[test]
fn a_hurt_mob_does_not_stay_seated() {
    let mut a = field(61, GameMode::Creative, 1, |_| None);
    let mob = calm(&mut a, COW, GROUND);
    a.world().entity_mut(mob).insert(eager_to_sit());
    a.ticks(5);
    assert!(sits(&mut a, mob));
    let hit = combat::Hit {
        damage: 1.0,
        cause: ActorDamageCause::Magic,
        attacker: None,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    };
    combat::hurt_mob(a.world(), mob, hit);
    let up = (0..20).any(|_| {
        a.ticks(1);
        !sits(&mut a, mob)
    });
    assert!(up);
}

/// A cow of the camel's speed that dashes as `config` says and thinks nothing.
fn dasher(a: &mut Arena, config: DashConfig) -> Entity {
    let mob = calm(a, COW, GROUND);
    let world = a.world();
    world
        .entity_mut(mob)
        .insert((config, MovementConfig { value: 0.09 }))
        .remove::<MobBrain>();
    derive_entity(world, mob);
    world.get_mut::<Rotation>(mob).unwrap().yaw = 0.0;
    a.ticks(3);
    mob
}

fn camel_dash() -> DashConfig {
    let group = Some("minecraft:camel_saddled");
    dash_component::compile(authored("minecraft:camel", group, "camel"))
}

/// `dash_action`: 20 times the speed ahead and 0.6 up, from the ground only,
/// once in 55 ticks; the flag shows the wait and a sound its end.
#[test]
fn a_dash_goes_ahead_once_per_cooldown() {
    let mut a = field(62, GameMode::Creative, 2, |_| None);
    let mob = dasher(&mut a, camel_dash());
    for power in [0.0, -1.0] {
        assert!(!dash(a.world(), mob, power), "{power}");
    }
    let before = a.world().get::<Velocity>(mob).unwrap().0;
    assert!(
        dash(a.world(), mob, 7.0),
        "more than all of it is all of it"
    );
    let push = a.world().get::<Velocity>(mob).unwrap().0 - before;
    assert!(push.distance(DVec3::new(0.0, 0.6, 1.8)) < 1.0e-6, "{push}");
    assert!(flag(&mut a, mob, actor_flags::HAS_DASH_COOLDOWN));
    a.packets();
    let mut ready = None;
    for tick in 1..=60 {
        assert!(!dash(a.world(), mob, 1.0), "again after {tick} ticks");
        a.ticks(1);
        let heard = a.packets().iter().any(|packet| {
            matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
                if &*sound.sound_event == "dash_ready")
        });
        if heard {
            ready = Some(tick);
            break;
        }
    }
    assert!(
        ready.is_some_and(|tick| (54..=56).contains(&tick)),
        "{ready:?}"
    );
    assert!(!flag(&mut a, mob, actor_flags::HAS_DASH_COOLDOWN));
    let went = a.feet(mob) - GROUND;
    assert!((5.0..16.0).contains(&went.z) && went.x == 0.0, "{went}");
    assert_eq!(went.y, 0.0);

    let before = a.world().get::<Velocity>(mob).unwrap().0;
    assert!(dash(a.world(), mob, 0.5), "half a charge");
    let push = a.world().get::<Velocity>(mob).unwrap().0 - before;
    assert!(push.distance(DVec3::new(0.0, 0.3, 0.9)) < 1.0e-6, "{push}");
}

#[test]
fn nothing_dashes_in_the_air_or_in_water_it_cannot_dash_in() {
    let water = block("minecraft:water");
    let mut a = field(63, GameMode::Creative, 1, move |pos| {
        (pos.y == 64 && pos.x > 6).then_some(water)
    });
    let mob = dasher(&mut a, camel_dash());
    let mut at = |feet: DVec3| {
        let world = a.world();
        world.get_mut::<Position>(mob).unwrap().0 = feet;
        world.get_mut::<Velocity>(mob).unwrap().0 = DVec3::ZERO;
        a.ticks(2);
        dash(a.world(), mob, 1.0)
    };
    assert!(!at(GROUND + DVec3::Y * 5.0), "in the air");
    assert!(!at(DVec3::new(10.5, SURFACE, 0.5)), "in water");
    assert!(at(GROUND));
}

/// The llama's caravan goal for cows.
fn follower() -> FollowCaravanGoal {
    let group = Some("minecraft:llama_unleashed");
    caravan::compile(authored("minecraft:llama", group, "cow")).unwrap()
}

fn herd(a: &mut Arena, count: i32) -> Vec<Entity> {
    (0..count)
        .map(|n| {
            let at = GROUND + DVec3::new(f64::from(n % 6) * 2.0 - 5.0, 0.0, f64::from(n / 6) * 2.0);
            let cow = calm(a, COW, at);
            a.world().entity_mut(cow).insert(follower());
            cow
        })
        .collect()
}

/// The members of the row that starts with `first`, in order.
fn row(a: &mut Arena, first: Entity, herd: &[Entity]) -> Vec<Entity> {
    let mut row = vec![first];
    while let Some(next) = herd.iter().copied().find(|cow| {
        let head = a.world().get::<CaravanHead>(*cow);
        head.map(|head| head.0) == row.last().copied()
    }) {
        assert!(!row.contains(&next), "a ring");
        row.push(next);
    }
    row
}

/// `behavior.follow_caravan`: behind a leashed one the others walk in one row
/// of ten at most, wherever it is led, until the lead comes off.
#[test]
fn a_caravan_forms_behind_a_lead_and_ends_with_it() {
    let mut a = field(64, GameMode::Creative, 2, |_| None);
    let herd = herd(&mut a, 13);
    a.move_player(GROUND + DVec3::X * 3.0);
    a.ticks(60);
    let mut joined = a.world().query_filtered::<(), With<InCaravan>>();
    assert_eq!(joined.iter(a.world()).count(), 0, "nobody is led");

    let player = a.player;
    assert!(attach(a.world(), herd[0], player));
    a.ticks(400);
    let caravan = row(&mut a, herd[0], &herd);
    assert_eq!(caravan.len(), 10, "{caravan:?}");
    assert_eq!(joined.iter(a.world()).count(), 9);

    // The player walks off, slowly enough for the lead.
    for step in 0..100 {
        a.move_player(GROUND + DVec3::new(3.0 + f64::from(step) * 0.2, 0.0, 0.0));
        a.ticks(3);
    }
    a.ticks(200);
    assert!(a.world().get::<Leashed>(herd[0]).is_some());
    assert_eq!(row(&mut a, herd[0], &herd), caravan, "it broke up");
    let feet: Vec<DVec3> = caravan.iter().map(|cow| a.feet(*cow)).collect();
    assert!(feet[0].x > 12.0, "{feet:?}");
    for pair in feet.windows(2) {
        assert!(pair[0].distance(pair[1]) < 6.0, "{feet:?}");
    }

    release(a.world(), herd[0], Some(player));
    a.ticks(3);
    assert_eq!(joined.iter(a.world()).count(), 0);
}

/// A row whose middle is gone ends there; the rest joins again from behind.
#[test]
fn a_caravan_closes_the_gap_a_lost_member_leaves() {
    let mut a = field(65, GameMode::Creative, 1, |_| None);
    let herd = herd(&mut a, 5);
    a.move_player(GROUND);
    let player = a.player;
    assert!(attach(a.world(), herd[0], player));
    a.ticks(200);
    let caravan = row(&mut a, herd[0], &herd);
    assert_eq!(caravan.len(), 5);
    a.world().despawn(caravan[2]);
    a.ticks(200);
    let left: Vec<Entity> = herd.into_iter().filter(|cow| *cow != caravan[2]).collect();
    assert_eq!(row(&mut a, caravan[0], &left).len(), 4);
}
