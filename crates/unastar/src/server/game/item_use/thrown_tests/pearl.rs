//! Ender pearls (`entity::projectile::pearl`).

use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacketData;
use jolyne::valentine::types::EnumsActorEvent;

use super::*;
use crate::entity::components::{Health, MainInventory};
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::player_life::{Dead, kill_player};
use crate::entity::projectile::pearl::{MAX_PER_THROWER, Pearl};
use crate::item::test_support::stack;
use crate::server::game::capture_replay::{BDS_PLAYER, FEET, SESSION};
use crate::world::scoreboard::PlayerUniqueId;

const RECORDED: &str = include_str!("../testdata/bds-ender-pearl.jsonl");
const PEARL: &str = "minecraft:ender_pearl";

/// What a landing does, in the order it is sent.
#[derive(Debug, PartialEq)]
enum Landing {
    /// Event, data, position.
    Level(i32, i32, DVec3),
    /// The eyes, the teleport cause, the source actor type, the ground.
    Moved(DVec3, i32, i32, bool),
    /// The hurt event's data and position.
    Hurt(i32, DVec3),
}

impl Landing {
    fn of(packet: &McpePacketData, player: u64) -> Option<Self> {
        Some(match packet {
            McpePacketData::LevelEventPacket(e) => {
                Self::Level(e.event_id, e.data, vec3(&e.position))
            }
            McpePacketData::MovePlayerPacket(m)
                if m.player_runtime_id.actor_runtime_id == player =>
            {
                let data = m.teleport_data.as_ref()?;
                Self::Moved(
                    vec3(&m.position),
                    data.teleportation_cause,
                    data.source_actor_type,
                    m.on_ground,
                )
            }
            McpePacketData::ActorEventPacket(e)
                if e.target_runtime_id.actor_runtime_id == player
                    && e.event_id == EnumsActorEvent::Hurt =>
            {
                Self::Hurt(e.data, vec3(e.fire_at_position.as_ref()?))
            }
            _ => return None,
        })
    }

    fn matches(&self, bds: &Self) -> bool {
        let near = |a: DVec3, b: DVec3| a.distance(b) < 0.002;
        match (self, bds) {
            (Self::Level(a, x, p), Self::Level(b, y, q)) => a == b && x == y && near(*p, *q),
            (Self::Moved(p, a, x, g), Self::Moved(q, b, y, h)) => {
                a == b && x == y && g == h && near(*p, *q)
            }
            (Self::Hurt(a, p), Self::Hurt(b, q)) => a == b && near(*p, *q),
            _ => false,
        }
    }
}

/// Throw a pearl the way the player looks and run `ticks` more ticks: what
/// each tick sent, the throw and the tick that announces the pearl first.
fn throw(h: &mut Replay, ticks: usize) -> Vec<Vec<McpePacketData>> {
    let mut sent = vec![use_item(h, stack(PEARL, 2))];
    for _ in 0..ticks {
        h.tick();
        sent.push(h.drain());
    }
    sent
}

fn landings(sent: &[Vec<McpePacketData>]) -> Vec<(usize, Landing)> {
    sent.iter()
        .enumerate()
        .flat_map(|(tick, packets)| {
            packets
                .iter()
                .filter_map(move |packet| Some((tick, Landing::of(packet, SESSION)?)))
        })
        .collect()
}

/// The recorded survival throw: the cooldown, the pearl, and in the tick it
/// lands the particles, the teleport, its two sounds and 5 fall damage.
#[test]
fn a_pearl_lands_its_thrower_like_bds() {
    let records = records(RECORDED);
    let bds_pearl = &native(&records, PEARL)[0];
    let added_at = records
        .iter()
        .find(|r| matches!(r.packet, McpePacketData::AddActorPacket(_)))
        .unwrap()
        .input;
    let expected: Vec<(usize, Landing)> = records
        .iter()
        .filter_map(|r| {
            let landing = Landing::of(&r.packet, BDS_PLAYER)?;
            Some(((r.input - added_at) as usize, landing))
        })
        .collect();
    assert_eq!(expected.len(), 5, "{expected:?}");

    let mut h = server();
    let player = h.player;
    // The recorded look: the pitch of the pearl's velocity.
    let v = vec3(&bds_pearl.velocity);
    look(&mut h, 0.0, (-v.y).atan2(v.z).to_degrees() as f32);
    let sent = throw(&mut h, 6);

    assert_same_actor(&added(&sent[0], PEARL)[0], bds_pearl, 1.0e-4, &[]);
    let cooldown = |packet: &McpePacketData| match packet {
        McpePacketData::PlayerStartItemCooldownPacket(c) => {
            Some((c.item_category.to_string(), c.duration_ticks))
        }
        _ => None,
    };
    let ours: Vec<_> = sent[0].iter().filter_map(cooldown).collect();
    let bds: Vec<_> = records.iter().filter_map(|r| cooldown(&r.packet)).collect();
    assert_eq!(ours, bds);

    let ours = landings(&sent);
    assert!(
        ours.len() == expected.len()
            && ours
                .iter()
                .zip(&expected)
                .all(|((t, a), (u, b))| t == u && a.matches(b)),
        "ours {ours:?}\nBDS  {expected:?}"
    );
    assert_eq!(h.world().get::<Health>(player).unwrap().current, 15.0);
    assert!(actors(&mut h, PEARL).is_empty());
}

/// A second pearl inside the 20 ticks of the first is not thrown and not
/// used up; one after them is, and is announced a tick later.
#[test]
fn a_cooling_pearl_is_not_thrown() {
    let mut h = server();
    let first = use_item(&mut h, stack(PEARL, 3));
    assert_eq!(added(&first, PEARL).len(), 1);
    let mut again = Vec::new();
    for tick in 1..=20 {
        if added(&click(&mut h), PEARL).len() == 1 {
            again.push(tick);
        }
    }
    assert_eq!(again, [20]);
    let player = h.player;
    let left = h
        .world()
        .get::<crate::entity::components::MainInventory>(player)
        .unwrap()
        .0
        .item(0)
        .unwrap()
        .count;
    assert_eq!(left, 1);
}

/// A player with as many pearls out as one may have throws no more and keeps
/// the item; those of others do not count.
#[test]
fn a_player_has_a_bounded_number_of_pearls_out() {
    let mut h = server();
    let player = h.player;
    let own = *h.world().get::<PlayerUniqueId>(player).unwrap();
    let other = PlayerUniqueId(own.0.wrapping_add(1));
    // Pearls that count and do nothing else.
    let mut out: Vec<Entity> = Vec::new();
    for thrower in [own, other] {
        for _ in 0..MAX_PER_THROWER {
            out.push(h.world().spawn(Pearl::thrown_by(thrower)).id());
        }
    }
    let count = |h: &mut Replay| {
        let main = h.world().get::<MainInventory>(player).unwrap();
        main.0.item(0).unwrap().count
    };
    assert_eq!(added(&use_item(&mut h, stack(PEARL, 3)), PEARL).len(), 0);
    assert_eq!(count(&mut h), 3);
    h.world().despawn(out[0]);
    assert_eq!(added(&use_held(&mut h), PEARL).len(), 1);
    assert_eq!(count(&mut h), 2);
}

/// Whether the player's box is free of blocks.
fn stands_free(h: &mut Replay) -> bool {
    let feet = feet(h) + DVec3::Y * 1.0e-6;
    let body = crate::registry::collision::Aabb::from_feet(feet, 0.6, 1.8 - 2.0e-6);
    !crate::entity::systems::physics::collides_with_blocks(h.world(), body)
}

#[test]
fn a_pearl_never_puts_its_thrower_into_a_block() {
    // Against a wall: next to it.
    let mut h = server();
    for y in -60..=-55 {
        for z in -1..=1 {
            h.set(IVec3::new(4, y, z), "minecraft:stone");
        }
    }
    throw(&mut h, 8);
    let at = feet(&mut h);
    assert!((3.6..3.7).contains(&at.x), "{at}");
    assert!(stands_free(&mut h), "{at}");

    // Against a ceiling: under it.
    let mut h = server();
    for x in -1..=1 {
        for z in -1..=1 {
            h.set(IVec3::new(x, -55, z), "minecraft:stone");
        }
    }
    look(&mut h, 0.0, -90.0);
    throw(&mut h, 8);
    let at = feet(&mut h);
    assert!((-56.9..-56.8).contains(&at.y), "{at}");
    assert!(stands_free(&mut h), "{at}");

    // At the end of a hole one block high: nowhere to stand, so it stays.
    let mut h = server();
    for x in 2..=6 {
        for z in -1..=1 {
            for y in -61..=-57 {
                if x == 6 || z != 0 || y != -59 {
                    h.set(IVec3::new(x, y, z), "minecraft:stone");
                }
            }
        }
    }
    let sent = throw(&mut h, 8);
    assert!(actors(&mut h, PEARL).is_empty(), "it landed");
    assert_eq!(landings(&sent).len(), 0);
    assert!(feet(&mut h).distance(FEET) < 1.0e-6);
}

/// Out of the world nobody follows, and the pearl does not stay in memory.
#[test]
fn a_pearl_that_falls_out_of_the_world_is_gone() {
    let mut h = server();
    for x in -1..=1 {
        for z in -1..=1 {
            for y in -64..=-61 {
                h.set(IVec3::new(x, y, z), "minecraft:air");
            }
        }
    }
    look(&mut h, 0.0, 90.0);
    let sent = throw(&mut h, 60);
    assert!(actors(&mut h, PEARL).is_empty());
    assert_eq!(landings(&sent).len(), 0);
    assert!(feet(&mut h).distance(FEET) < 1.0e-6);
}

/// A pearl no player threw keeps no chunk in memory: it ends where the loaded
/// ones do. (One that was thrown: `dimension/travel/tests/across.rs`.)
#[test]
fn a_pearl_nobody_threw_does_not_wait_in_an_unloaded_chunk() {
    let mut h = server();
    let player = h.player;
    let far = DVec3::new(40_000.5, 0.0, 0.5);
    let pearl = spawn_mob(h.world(), PEARL, far, 0.0, SpawnCause::Spawned).unwrap();
    h.world()
        .get_mut::<crate::entity::projectile::ProjectileFlight>(pearl)
        .unwrap()
        .owner = Some(player);
    h.tick();
    assert!(actors(&mut h, PEARL).is_empty());
    assert!(feet(&mut h).distance(FEET) < 1.0e-6);
}

#[test]
fn a_pearl_leaves_the_dead_and_the_gone_alone() {
    // Still dead when it lands, a few blocks ahead.
    let mut h = server();
    look(&mut h, -90.0, 30.0);
    let player = h.player;
    use_item(&mut h, stack(PEARL, 1));
    assert!(kill_player(h.world(), player));
    h.drain();
    let mut sent = Vec::new();
    for _ in 0..20 {
        h.tick();
        sent.push(h.drain());
    }
    assert!(actors(&mut h, PEARL).is_empty(), "it landed");
    assert!(
        !landings(&sent)
            .iter()
            .any(|(_, landing)| matches!(landing, Landing::Moved(..) | Landing::Level(2013, ..))),
        "{sent:?}"
    );
    assert!(h.world().get::<Dead>(player).is_some());

    // Gone from the server.
    let mut h = server();
    look(&mut h, -90.0, 30.0);
    use_item(&mut h, stack(PEARL, 1));
    h.server.despawn_player(SESSION);
    for _ in 0..20 {
        h.tick();
    }
    assert!(actors(&mut h, PEARL).is_empty(), "it landed");
}

/// One pearl in twenty brings an endermite; none does with `doMobSpawning`
/// off (the definition's `minecraft:no_spawn` group).
#[test]
fn pearls_bring_endermites_unless_mobs_do_not_spawn() {
    let endermites = |spawning: bool| {
        let mut h = server();
        h.world().resource_mut::<GameRules>().do_mob_spawning = spawning;
        for _ in 0..10 {
            for z in -4..=4 {
                for x in -3..=3 {
                    let above = DVec3::new(f64::from(x) + 0.5, -59.9, f64::from(z) + 0.5);
                    spawn_mob(h.world(), PEARL, above, 0.0, SpawnCause::Spawned).unwrap();
                }
            }
            // Each falls the last tenth of a block.
            for _ in 0..6 {
                h.tick();
            }
            h.drain();
        }
        assert!(actors(&mut h, PEARL).is_empty(), "every pearl landed");
        actors(&mut h, "minecraft:endermite").len()
    };
    assert_eq!(endermites(false), 0);
    // 630 pearls at 5 %: 31.5 on average, 5.5 the standard deviation.
    let brought = endermites(true);
    assert!((9..=55).contains(&brought), "{brought}");
}
