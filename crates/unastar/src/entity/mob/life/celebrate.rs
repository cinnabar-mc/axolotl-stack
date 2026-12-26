//! `minecraft:celebrate_hunt`: a mob whose kill passes `celebration_targets`
//! celebrates for `duration` seconds, and with `broadcast` every living mob
//! with the component within `radius` of it celebrates too: `CELEBRATING` is
//! set (the client's piglin dances on `query.is_celebrating`) and the
//! celebration sound repeats after every interval.
//!
//! After one hunt in ten they all dance instead (`CELEBRATING_SPECIAL`, for which the
//! client's piglin has its other animation). Provisional: that a celebrating mob
//! fights on.

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_flags;
use rand::Rng;

use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::Position;
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::set_flag;
use crate::entity::mob::components::CelebrateHuntConfig;
use crate::entity::mob::constants::TICKS_PER_SECOND;
use crate::entity::mob::events::MobFacts;
use crate::entity::mob::life::anger::head;
use crate::entity::mob::net::sound::queue_synced_sound;
use crate::entity::mob::state::{Dead, LastHurt};

/// How often a hunt ends with a dance, of everybody in reach or nobody (BDS 1.26.71:
/// 19 of 262 hunts, each with all of its 2 to 16 piglins; Java Edition's chance is
/// this one).
const DANCE_CHANCE: f64 = 0.1;

/// The mob celebrates a hunt.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Celebrating {
    pub until_tick: u64,
    pub next_sound_tick: u64,
}

/// `prey` died: the mob that killed it celebrates when it hunts such prey.
pub fn hunted(world: &mut World, prey: Entity) {
    let Some(hunter) = world.get::<LastHurt>(prey).and_then(|hurt| hurt.attacker) else {
        return;
    };
    let Some(config) = world.get::<CelebrateHuntConfig>(hunter).cloned() else {
        return;
    };
    let hunts = config.targets.evaluate(&MobFacts {
        world,
        entity: prey,
        other: Some(hunter),
    });
    let Some(centre) = world.get::<Position>(hunter).map(|position| position.0) else {
        return;
    };
    if !hunts || world.get::<Dead>(hunter).is_some() {
        return;
    }
    let mut party = vec![hunter];
    if config.broadcast {
        let mut others = world.query_filtered::<(Entity, &Position), (
            With<CelebrateHuntConfig>,
            With<MobKind>,
            Without<Dead>,
        )>();
        party.extend(
            others
                .iter(world)
                .filter(|(mob, feet)| {
                    *mob != hunter
                        && feet.0.distance_squared(centre) <= config.radius * config.radius
                })
                .map(|(mob, _)| mob),
        );
    }
    let now = world.resource::<TickCounter>().current;
    let dances = world
        .resource_mut::<EntityRandom>()
        .0
        .gen_bool(DANCE_CHANCE);
    for mob in party {
        let ticks = world
            .get::<CelebrateHuntConfig>(mob)
            .map_or(0, |config| config.ticks);
        let mut entity = world.entity_mut(mob);
        entity.insert(Celebrating {
            until_tick: now + ticks,
            next_sound_tick: now,
        });
        set_flag(&mut entity, actor_flags::CELEBRATING, !dances);
        set_flag(&mut entity, actor_flags::CELEBRATING_SPECIAL, dances);
    }
}

/// System (exclusive, `EntityLogicSet`): the celebration's sounds and end.
pub fn tick_celebrations(
    world: &mut World,
    mobs: &mut QueryState<(Entity, &Celebrating)>,
    mut due: Local<Vec<(Entity, Celebrating)>>,
) {
    let now = world.resource::<TickCounter>().current;
    due.extend(
        mobs.iter(world)
            .filter(|(_, party)| now >= party.until_tick || now >= party.next_sound_tick)
            .map(|(mob, party)| (mob, *party)),
    );
    for (mob, party) in due.drain(..) {
        let config = world
            .get::<CelebrateHuntConfig>(mob)
            .filter(|_| world.get::<Dead>(mob).is_none())
            .cloned();
        let Some(config) = config.filter(|_| now < party.until_tick) else {
            let mut entity = world.entity_mut(mob);
            entity.remove::<Celebrating>();
            set_flag(&mut entity, actor_flags::CELEBRATING, false);
            set_flag(&mut entity, actor_flags::CELEBRATING_SPECIAL, false);
            continue;
        };
        if let Some(sound) = &config.sound
            && let Some(at) = head(world, mob)
        {
            queue_synced_sound(world, Some(mob), at, sound, -1);
        }
        let (min, max) = config.sound_interval;
        let draw = world.resource_mut::<EntityRandom>().0.r#gen::<f32>();
        let wait = ((min + (max - min) * draw) * TICKS_PER_SECOND) as u64;
        if let Some(mut party) = world.get_mut::<Celebrating>(mob) {
            party.next_sound_tick = now + wait.max(1);
        }
    }
}
