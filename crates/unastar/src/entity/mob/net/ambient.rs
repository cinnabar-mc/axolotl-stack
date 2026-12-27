//! Ambient sound event names (`minecraft:ambient_sound_interval`, see
//! `mob::components::ambient`).
//!
//! BDS never sends ambient sounds: the client times and plays them from the
//! actor data the component writes. The server's only ongoing work is
//! choosing the event name: the first `event_names` entry whose Molang condition
//! holds wins (the chicken's `ambient.baby` while it is a baby), else
//! `event_name`. A mob looks every [`AMBIENT_NAME_TICKS_PER_SECOND`] of its
//! interval, the first time that long after it spawned: BDS 1.26.51 named a drowned
//! summoned under water `ambient.in.water` 81 ticks later, 48 of 48
//! (`testdata/bds-1.26.51-drowned-ambient.json`), and BDS 1.26.71 young pigs,
//! pandas, chickens, bears, cats and wolves `ambient.baby` after 60.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_data_i_ds as ids;
use jolyne::valentine::types::DataItemEntryPayload;
use rand::SeedableRng;
use rand::rngs::StdRng;
use unastar_rules::molang::eval::evaluate_num;

use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::combat::death::{RewardMolang, last_hit_by_player};
use crate::entity::mob::components::AmbientSoundConfig;
use crate::entity::mob::constants::AMBIENT_NAME_TICKS_PER_SECOND;
use crate::entity::mob::state::Dead;

/// When a mob next looks for its ambient sound's name.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NextAmbientName {
    tick: u64,
}

/// A mob with an ambient sound and when it looks for its name.
type Sounding = (
    Entity,
    &'static AmbientSoundConfig,
    Option<&'static NextAmbientName>,
);

/// System (exclusive, `EntityLogicSet`): put each mob whose turn it is on the
/// first conditional ambient sound name whose condition holds.
pub fn update_ambient_sound_names(
    world: &mut World,
    mobs: &mut QueryState<Sounding, Without<Dead>>,
    mut turns: Local<Vec<(Entity, u64)>>,
    mut changes: Local<Vec<(Entity, Arc<str>)>>,
) {
    let now = world
        .resource::<crate::ecs::resources::TickCounter>()
        .current;
    let seed = {
        use rand::Rng;
        world
            .get_resource_or_init::<crate::entity::EntityRandom>()
            .0
            .r#gen::<u64>()
    };
    for (mob, config, next) in mobs.iter(world) {
        if config.event_names.is_empty() || next.is_some_and(|next| now < next.tick) {
            continue;
        }
        let wait = (config.interval * AMBIENT_NAME_TICKS_PER_SECOND).max(1.0) as u64;
        turns.push((mob, wait));
        // It just came into the world.
        if next.is_none() {
            continue;
        }
        let mut ctx = RewardMolang {
            world,
            mob,
            last_hit_by_player: last_hit_by_player(world, mob),
            rng: StdRng::seed_from_u64(seed ^ mob.to_bits()),
        };
        let name = config
            .event_names
            .iter()
            .find(|(condition, _)| {
                evaluate_num(condition, &mut ctx).is_ok_and(|value| value != 0.0)
            })
            .map_or(&config.event_name, |(_, name)| name);
        let current = world.get::<EntityMetadata>(mob).and_then(|metadata| {
            match metadata.get(ids::AMBIENT_SOUND_EVENT_NAME) {
                Some(DataItemEntryPayload::DataItemStringPayload(value)) => {
                    Some(*value.value == **name)
                }
                _ => None,
            }
        });
        if current != Some(true) {
            changes.push((mob, Arc::clone(name)));
        }
    }
    for (mob, wait) in turns.drain(..) {
        world
            .entity_mut(mob)
            .insert(NextAmbientName { tick: now + wait });
    }
    for (mob, name) in changes.drain(..) {
        if let Some(mut metadata) = world.get_mut::<EntityMetadata>(mob) {
            metadata.set_string(ids::AMBIENT_SOUND_EVENT_NAME, &*name);
        }
    }
}
