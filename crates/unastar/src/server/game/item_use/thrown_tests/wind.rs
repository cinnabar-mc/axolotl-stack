//! Wind charges (`entity::projectile::wind`).

use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacketData;

use super::*;
use crate::entity::components::{
    ActiveEffect, ArmourInventory, EffectType, Health, PlayerInput, PlayerState, Velocity,
};
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::player_life::authority::PlayerMotion;
use crate::entity::player_life::environment::PlayerFall;
use crate::entity::systems::BlockSource;
use crate::item::test_support::stack;
use crate::registry::BlockRegistry;
use crate::registry::block::StateValue;
use crate::server::game::blocks::write_block;
use crate::server::game::capture_replay::{FEET, SESSION};

const CHARGE: &str = "minecraft:wind_charge";
const ACTOR: &str = "minecraft:wind_charge_projectile";

/// The wind charges the throwables capture threw ahead: launched below the
/// eyes, faster than the actor's own power, critical, with their owner. The
/// spread is a draw, so the velocity only has to be as near as BDS's own are.
/// (The third, thrown at the feet, bursts here in the tick it is thrown and
/// is never announced; BDS announces it.)
#[test]
fn thrown_wind_charges_look_like_bds() {
    let records = records(THROWABLES);
    let bds = native(&records, ACTOR);
    assert_eq!(bds.len(), 3);
    for charge in &bds[..2] {
        let mut h = server();
        look(&mut h, -90.0, 0.0);
        let sent = use_item(&mut h, stack(CHARGE, 1));
        assert_same_actor(&added(&sent, ACTOR)[0], charge, 0.12, &[]);
        let cooldown = sent.iter().find_map(|packet| match packet {
            McpePacketData::PlayerStartItemCooldownPacket(c) => {
                Some((c.item_category.to_string(), c.duration_ticks))
            }
            _ => None,
        });
        assert_eq!(cooldown, Some(("minecraft:wind_charge".to_owned(), 10)));
        let next = use_item(&mut h, stack(CHARGE, 1));
        assert!(added(&next, ACTOR).is_empty(), "thrown while cooling down");
    }
}

/// Throw a wind charge at the player's own feet and return what the tick it
/// bursts in sent (it hits the floor in its first tick).
fn burst(h: &mut Replay) -> Vec<McpePacketData> {
    look(h, 0.0, 90.0);
    let sent = use_item(h, stack(CHARGE, 1));
    assert!(actors(h, ACTOR).is_empty(), "it burst");
    sent
}

/// The burst's event and sound where it hit, the thrower thrown up unhurt,
/// and a mob beside it pushed away.
#[test]
fn a_burst_throws_its_thrower_up_and_hurts_nobody() {
    let mut h = server();
    let player = h.player;
    let cow = spawn_mob(
        h.world(),
        "minecraft:cow",
        FEET + DVec3::X * 1.6,
        0.0,
        SpawnCause::Spawned,
    )
    .unwrap();
    let healthy = h.world().get::<Health>(cow).unwrap().current;
    let sent = burst(&mut h);
    // Announced, then gone, though it burst in the tick it was thrown.
    let shown = added(&sent, ACTOR);
    assert_eq!(shown.len(), 1);
    let id = shown[0].target_actor_id.actor_unique_id;
    let removed = sent.iter().any(|packet| {
        matches!(packet, McpePacketData::RemoveActorPacket(remove)
            if remove.target_actor_id.actor_unique_id == id)
    });
    assert!(
        removed
            || h.drain().iter().any(|packet| {
                matches!(packet, McpePacketData::RemoveActorPacket(remove)
            if remove.target_actor_id.actor_unique_id == id)
            })
    );
    assert!(sent.iter().any(|packet| matches!(packet,
        McpePacketData::LevelEventPacket(e)
            if e.event_id == 3614 && vec3(&e.position).distance(FEET + DVec3::Y * 0.25) < 0.01)));
    assert!(
        sounds(&sent)
            .iter()
            .any(|(name, at, _)| name == "wind_charge.burst"
                && at.distance(FEET + DVec3::Y * 0.25) < 0.01)
    );
    let motion = sent
        .iter()
        .find_map(|packet| match packet {
            McpePacketData::SetActorMotionPacket(m)
                if m.target_runtime_id.actor_runtime_id == SESSION =>
            {
                Some(vec3(&m.motion))
            }
            _ => None,
        })
        .expect("the thrower is pushed");
    assert!(
        motion.y > 0.9 && motion.y > 10.0 * motion.x.hypot(motion.z),
        "{motion}"
    );
    assert_eq!(h.world().get::<Health>(player).unwrap().current, 20.0);
    let pushed = h.world().get::<Velocity>(cow).unwrap().0;
    assert!(pushed.x > 0.1, "{pushed}");
    assert_eq!(h.world().get::<Health>(cow).unwrap().current, healthy);
}

/// A charge that hits nothing leaves the world's loaded part for good and
/// is not kept.
#[test]
fn a_wind_charge_into_the_sky_is_not_kept() {
    let mut h = server();
    look(&mut h, 0.0, -90.0);
    use_item(&mut h, stack(CHARGE, 1));
    // 320 is the top of the world, 64 above it the end: 443 blocks.
    for _ in 0..230 {
        h.tick();
    }
    assert!(actors(&mut h, ACTOR).is_empty());
}

/// Stand the player at `feet` as if it had just landed there after falling
/// `distance`: the health it costs.
fn land(h: &mut Replay, feet: DVec3, distance: f64) -> f32 {
    let player = h.player;
    let world = h.world();
    world.get_mut::<Position>(player).unwrap().0 = feet + DVec3::Y * PLAYER_EYE_HEIGHT;
    world.get_mut::<Health>(player).unwrap().current = 20.0;
    world.get_mut::<PlayerFall>(player).unwrap().landing = Some(distance);
    h.tick();
    let health = h.world().get::<Health>(player).unwrap().current;
    h.drain();
    20.0 - health
}

/// Thrown up by a burst, a player lands unhurt where it started from, and
/// hurts itself only for what it falls below that. Once it stands again a
/// fall counts in full.
#[test]
fn a_burst_spares_the_fall_back_to_where_it_started() {
    let mut h = server();
    let player = h.player;
    let ledge = FEET + DVec3::Y * 11.0;
    for x in -1..=1 {
        for z in -1..=1 {
            h.set(IVec3::new(x, -50, z), "minecraft:stone");
        }
    }
    assert_eq!(land(&mut h, ledge, 8.0), 5.0, "a fall without a burst");
    let settle = |h: &mut Replay| {
        for _ in 0..25 {
            h.world().get_mut::<PlayerInput>(player).unwrap().on_ground = true;
            h.tick();
        }
        h.world().get_mut::<PlayerInput>(player).unwrap().on_ground = false;
        h.drain();
    };
    settle(&mut h);
    burst(&mut h);
    assert_eq!(land(&mut h, ledge, 8.0), 0.0);
    settle(&mut h);
    burst(&mut h);
    // 19 blocks down from the top of the throw, 11 below the ledge.
    assert_eq!(land(&mut h, FEET, 19.0), 8.0);
    settle(&mut h);
    assert_eq!(land(&mut h, FEET, 8.0), 5.0, "the burst is over");
}

/// What the falls after a burst cost on BDS 1.26.71, from ledges of up to 16 blocks: a wind
/// charge's spares all above the ledge, a breeze's nothing. How high a player rose was read
/// every other tick there, so a fall that is not spared may cost one point more or less.
#[test]
fn falls_after_bursts_cost_as_much_as_on_bds() {
    use crate::entity::mob::components::explode::Explode;
    use crate::entity::projectile::wind::go_off;
    use crate::server::game::nature::zones::Doer;
    #[derive(serde::Deserialize)]
    struct Recorded {
        /// Whose charge, the ledge's height, how high over the floor the player rose, and
        /// what the fall to the floor cost.
        falls: Vec<(String, i32, f64, f32)>,
    }
    let text = include_str!("../../../../entity/mob/testdata/bds-1.26.71-wind.json");
    let recorded: Recorded = serde_json::from_str(text).unwrap();
    assert_eq!(recorded.falls.len(), 12);
    for (of, high, top, bds) in recorded.falls {
        let mut h = server();
        let player = h.player;
        let ledge = FEET + DVec3::Y * f64::from(high);
        let under = ledge.floor().as_ivec3() - IVec3::Y;
        if high > 0 {
            h.set(under, "minecraft:stone");
        }
        h.world().get_mut::<Position>(player).unwrap().0 = ledge + DVec3::Y * PLAYER_EYE_HEIGHT;
        if of == "wind" {
            burst(&mut h);
        } else {
            let world = h.world();
            let actor = "minecraft:breeze_wind_charge_projectile";
            let charge = spawn_mob(world, actor, ledge, 0.0, SpawnCause::Spawned).unwrap();
            let config = world.get::<Explode>(charge).unwrap().config.clone();
            let centre = ledge + DVec3::Y * 0.25;
            go_off(
                world,
                &config,
                (charge, None, Doer::Nobody),
                (centre, centre),
            );
            world.despawn(charge);
        }
        if high > 0 {
            h.set(under, "minecraft:air");
        }
        let ours = land(&mut h, FEET, top);
        // It has 20 to lose here.
        let bds = bds.min(20.0);
        let off = if of == "wind" { 0.0 } else { 1.0 };
        assert!(
            (ours - bds).abs() <= off,
            "{of} {high}: BDS {bds}, ours {ours}"
        );
    }
}

/// A burst spares the fall it caused, not one from wherever a glide, flight,
/// water, levitation or a ladder took the player afterwards.
#[test]
fn a_burst_does_not_spare_a_fall_something_else_caused() {
    let mut h = server();
    let player = h.player;
    let at_feet = FEET.floor().as_ivec3();
    h.world()
        .get_mut::<ArmourInventory>(player)
        .unwrap()
        .set_chestplate(stack("minecraft:elytra", 1))
        .unwrap();
    let (ladder, air) = (state("minecraft:ladder", &[]), state("minecraft:air", &[]));
    for way in ["glide", "flight", "water", "levitation", "ladder"] {
        h.world().get_mut::<PlayerInput>(player).unwrap().on_ground = false;
        burst(&mut h);
        assert_eq!(land(&mut h, FEET, 8.0), 0.0, "{way}: spared without it");
        for _ in 0..12 {
            h.tick();
        }
        let carried = |h: &mut Replay, on: bool| match way {
            "glide" => h.world().get_mut::<PlayerState>(player).unwrap().gliding = on,
            "flight" => h.world().get_mut::<PlayerState>(player).unwrap().flying = on,
            "water" => {
                let mut motion = h.world().get_mut::<PlayerMotion>(player).unwrap();
                motion.body.in_water = on;
            }
            "levitation" if on => {
                let effect = ActiveEffect::new(0, 100);
                crate::entity::effects::give(h.world(), player, EffectType::LEVITATION, effect);
            }
            "levitation" => {
                crate::entity::effects::clear(h.world(), player);
            }
            // Without block updates: nothing holds the ladder.
            _ => write_block(h.world(), at_feet, if on { ladder } else { air }, false),
        };
        carried(&mut h, true);
        h.tick();
        carried(&mut h, false);
        assert_eq!(land(&mut h, FEET, 8.0), 5.0, "{way}");
        for _ in 0..12 {
            h.tick();
        }
        h.drain();
    }
}

fn state(name: &str, values: &[(&str, StateValue)]) -> u32 {
    let entry = BlockRegistry::vanilla().get_by_name(name).unwrap();
    values
        .iter()
        .fold(entry.default_state_id, |state, (property, value)| {
            entry.with_state_value(state, property, *value).unwrap()
        })
}

/// Whether the byte `property` of the block at `pos` is set.
fn is_set(h: &mut Replay, pos: IVec3, property: &str) -> bool {
    let id = h.world().block_at(pos).unwrap();
    let entry = BlockRegistry::vanilla().get_by_runtime_id(id).unwrap();
    entry.state_value(id, property) == Some(StateValue::Byte(1))
}

/// A burst opens the door, trapdoor and gate beside it once each, puts the
/// candle out and leaves the iron door; it presses buttons and throws levers.
#[test]
fn a_burst_works_the_blocks_around_it() {
    use StateValue::{Byte, Int};
    let mut h = server();
    for (door, x) in [("minecraft:wooden_door", 1), ("minecraft:iron_door", -1)] {
        let lower = state(door, &[("upper_block_bit", Byte(0))]);
        let upper = state(door, &[("upper_block_bit", Byte(1))]);
        write_block(h.world(), IVec3::new(x, -60, 0), lower, false);
        write_block(h.world(), IVec3::new(x, -59, 0), upper, false);
    }
    let (trapdoor, gate, candle) = (
        IVec3::new(0, -60, 1),
        IVec3::new(0, -60, -1),
        IVec3::new(1, -60, 1),
    );
    write_block(h.world(), trapdoor, state("minecraft:trapdoor", &[]), false);
    write_block(h.world(), gate, state("minecraft:fence_gate", &[]), false);
    let lit = state("minecraft:candle", &[("lit", Byte(1))]);
    write_block(h.world(), candle, lit, false);
    burst(&mut h);
    assert!(is_set(&mut h, IVec3::new(1, -60, 0), "open_bit"));
    assert!(!is_set(&mut h, IVec3::new(-1, -60, 0), "open_bit"));
    assert!(is_set(&mut h, trapdoor, "open_bit"));
    assert!(is_set(&mut h, gate, "open_bit"));
    assert!(!is_set(&mut h, candle, "lit"));

    let mut h = server();
    let (button, lever) = (IVec3::new(1, -60, 0), IVec3::new(-1, -60, 0));
    let up = state("minecraft:stone_button", &[("facing_direction", Int(1))]);
    write_block(h.world(), button, up, false);
    let up = state(
        "minecraft:lever",
        &[("lever_direction", StateValue::Str("up_north_south"))],
    );
    write_block(h.world(), lever, up, false);
    burst(&mut h);
    assert!(is_set(&mut h, button, "button_pressed_bit"));
    assert!(is_set(&mut h, lever, "open_bit"));
}
