//! Sniffer eggs in a running server.

use bevy_ecs::prelude::{Entity, With};
use glam::{DVec3, IVec3};
use jolyne::valentine::{McpePacketData, actor_flags};
use unastar_data::game_rules::GameRuleValue;

use super::{name, value};
use crate::ecs::TickCounter;
use crate::entity::components::Position;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::MobKind;
use crate::registry::block::StateValue;
use crate::server::game::capture_replay::Replay;
use crate::server::game::growth::sniffer_egg::{EggTicks, tick_eggs};
use crate::world::ecs::{ChunkData, ChunkManager, ChunkPosition, world_to_chunk_coords};
use crate::world::rules::GameRules;

/// On the replay's stone floor, in reach of the player.
const SPOT: IVec3 = IVec3::new(2, -60, 0);

fn due(h: &mut Replay) -> Option<u64> {
    h.world().resource::<EggTicks>().due_at(SPOT)
}

fn now(h: &mut Replay) -> u64 {
    h.world().resource::<TickCounter>().current
}

/// Let the egg's wait pass; the sounds of the tick it ends in.
fn sleep(h: &mut Replay) -> Vec<String> {
    let due = due(h).expect("the egg waits");
    h.world().resource_mut::<TickCounter>().current = due - 1;
    h.drain();
    let mut sounds = Vec::new();
    for _ in 0..4 {
        h.tick();
        sounds.extend(h.drain().into_iter().filter_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) => Some(sound.sound_event.to_string()),
            _ => None,
        }));
    }
    sounds
}

fn cracks(h: &mut Replay) -> StateValue {
    value(h.world(), SPOT, "cracked_state")
}

/// An egg cracks twice and hatches one snifflet: each step takes a third of
/// 20 minutes, or of 10 on moss, plus up to 15 seconds.
#[test]
fn a_sniffer_egg_cracks_twice_and_hatches() {
    for (ground, third) in [
        ("minecraft:stone", 8000),
        ("minecraft:moss_block", 4000),
        ("minecraft:pale_moss_block", 4000),
    ] {
        let mut h = Replay::new();
        h.set(SPOT - IVec3::Y, ground);
        h.set(SPOT, "minecraft:sniffer_egg");
        h.tick();
        for crack in ["no_cracks", "cracked", "max_cracked"] {
            assert_eq!(cracks(&mut h), StateValue::Str(crack), "{ground}");
            let wait = due(&mut h).expect("it waits") - now(&mut h);
            assert!((third - 5..third + 300).contains(&wait), "{ground}: {wait}");
            let sounds = sleep(&mut h);
            let expected = if crack == "max_cracked" {
                "block.sniffer_egg.hatch"
            } else {
                "block.sniffer_egg.crack"
            };
            assert_eq!(
                sounds.iter().filter(|sound| *sound == expected).count(),
                1,
                "{ground}, {crack}: {sounds:?}"
            );
        }
        assert_eq!(name(h.world(), SPOT), "air");
        assert_eq!(due(&mut h), None);
        let world = h.world();
        let hatched: Vec<(Entity, DVec3)> = world
            .query_filtered::<(Entity, &Position), With<MobKind>>()
            .iter(world)
            .map(|(mob, position)| (mob, position.0))
            .collect();
        let [(baby, feet)] = hatched.as_slice() else {
            panic!("{} mobs hatched", hatched.len());
        };
        let kind = &world.get::<MobKind>(*baby).unwrap().0;
        assert_eq!(&*kind.identifier, "minecraft:sniffer");
        let flags = world.get::<ActorFlags>(*baby).unwrap();
        assert_eq!(flags.get(actor_flags::BABY), Ok(true));
        assert!(feet.distance(SPOT.as_dvec3() + DVec3::splat(0.5)) < 2.0);
    }
}

/// An egg that is broken and set again waits its full time.
#[test]
fn a_new_egg_waits_from_the_start() {
    let mut h = Replay::new();
    h.set(SPOT, "minecraft:sniffer_egg");
    h.tick();
    let first = due(&mut h).expect("it waits");
    h.world().resource_mut::<TickCounter>().current += 7000;
    h.set(SPOT, "minecraft:air");
    assert_eq!(due(&mut h), None);
    h.set(SPOT, "minecraft:sniffer_egg");
    h.tick();
    let second = due(&mut h).expect("it waits");
    assert!(second >= first + 6700);
    // The first egg's time comes and goes.
    h.world().resource_mut::<TickCounter>().current = first;
    h.tick();
    assert_eq!(cracks(&mut h), StateValue::Str("no_cracks"));
}

/// The egg's chunk unloads and is back `away` ticks later.
fn reload(h: &mut Replay, away: u64) {
    let (x, z) = world_to_chunk_coords(SPOT.x, SPOT.z);
    let world = h.world();
    let chunk = world
        .resource_mut::<ChunkManager>()
        .remove_by_coords(x, z)
        .expect("a loaded chunk");
    let data = world
        .entity_mut(chunk)
        .take::<ChunkData>()
        .expect("the chunk's blocks");
    world.resource_mut::<TickCounter>().current += away;
    tick_eggs(world);
    world.entity_mut(chunk).insert(data);
    world
        .resource_mut::<ChunkManager>()
        .insert(ChunkPosition::new(x, z), chunk);
}

/// An egg hatches however often its chunk unloads, without any random tick:
/// its wait goes on, a crack that came meanwhile shows once it is back, and
/// after a restart it waits that one crack again.
#[test]
fn an_egg_hatches_although_its_chunk_unloads() {
    let mut h = Replay::new();
    h.world()
        .resource_mut::<GameRules>()
        .set_value("randomtickspeed", GameRuleValue::Int(0))
        .expect("randomtickspeed is a game rule");
    h.set(SPOT, "minecraft:sniffer_egg");
    h.tick();
    let first = due(&mut h).expect("it waits");
    reload(&mut h, 3000);
    h.tick();
    assert_eq!(due(&mut h), Some(first), "one wait an egg");
    assert_eq!(cracks(&mut h), StateValue::Str("no_cracks"));

    reload(&mut h, 8000);
    assert_eq!(due(&mut h), None);
    h.tick();
    assert_eq!(cracks(&mut h), StateValue::Str("cracked"));

    // A restarted server knows of no egg until the chunk loads.
    h.tick();
    h.world().insert_resource(EggTicks::default());
    reload(&mut h, 0);
    h.tick();
    let wait = due(&mut h).expect("it waits again") - now(&mut h);
    assert!((8000 - 5..8300).contains(&wait), "{wait}");
    sleep(&mut h);
    assert_eq!(cracks(&mut h), StateValue::Str("max_cracked"));
    sleep(&mut h);
    assert_eq!(name(h.world(), SPOT), "air");
}
