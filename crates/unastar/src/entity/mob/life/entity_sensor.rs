//! `minecraft:entity_sensor` (compiled in `mob::components::entity_sensor`):
//! a mob counts the actors near it that pass a filter and fires an event
//! when the count is in bounds (the armadillo's threats).
//!
//! Every subsensor looks on its own clock: `cooldown` seconds plus one tick
//! apart, whether or not it fired. It counts the players (spectators
//! excepted) and living mobs whose boxes touch its area: the mob's own box
//! grown by the range on every side, or with an absolute range the box of
//! those half extents around the mob's feet, both raised by `y_offset`. The
//! mob itself never counts. Its event fires when at least `minimum_count`
//! and at most `maximum_count` of them pass the filter (each as `other`)
//! and, with `require_all`, none fails it.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::actor_flags;

use crate::ecs::TickCounter;
use crate::entity::components::{GameMode, PhysicsBody, Player, Position, Rotation};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::nearby::{MobView, Nearby, PlayerView};
use crate::entity::mob::components::entity_sensor::Subsensor;
use crate::entity::mob::components::{EntitySensorClock, EntitySensorConfig};
use crate::entity::mob::constants::{PLAYER_BOX_HEIGHT, PLAYER_BOX_WIDTH};
use crate::entity::mob::events::{MobFacts, fire_named};
use crate::entity::mob::state::Dead;
use crate::registry::collision::Aabb;

type Looking = (Entity, EntitySensorConfig, usize);
type BodyQuery = (
    Entity,
    &'static Position,
    &'static PhysicsBody,
    &'static ActorFlags,
    Has<Dead>,
);

/// System (exclusive, `EntityLogicSet`): every subsensor whose clock ran out
/// looks around.
#[allow(clippy::type_complexity)]
pub fn tick_entity_sensors(
    world: &mut World,
    sensors: &mut QueryState<
        (Entity, &EntitySensorConfig, &mut EntitySensorClock),
        (With<MobKind>, Without<Dead>),
    >,
    mobs: &mut QueryState<BodyQuery, With<MobKind>>,
    players: &mut QueryState<(Entity, &Position, &Rotation, Option<&GameMode>), With<Player>>,
    mut nearby: Local<Nearby>,
    mut looking: Local<Vec<Looking>>,
) {
    let now = world.resource::<TickCounter>().current;
    for (mob, config, mut clock) in sensors.iter_mut(world) {
        for (index, sensor) in config.subsensors.iter().enumerate() {
            let Some(next) = clock.0.get_mut(index).filter(|next| **next <= now) else {
                continue;
            };
            *next = now + sensor.interval;
            looking.push((mob, config.clone(), index));
        }
    }
    if looking.is_empty() {
        return;
    }
    // Most sensors only ask for players.
    let all = looking.iter().any(|(_, config, _)| !config.players_only);
    nearby.rebuild(
        players
            .iter(world)
            .filter(|(.., mode)| *mode != Some(&GameMode::Spectator))
            .map(|(entity, position, rotation, _)| PlayerView::new(entity, position.0, rotation)),
        all.then(|| mobs.iter(world))
            .into_iter()
            .flatten()
            .filter(|(.., dead)| !dead)
            .map(|(entity, position, body, flags, _)| MobView {
                entity,
                feet: position.0,
                width: body.width,
                height: body.height,
                baby: flags.get(actor_flags::BABY).unwrap_or(false),
                in_love: false,
                dead: false,
            }),
    );
    for (mob, config, index) in looking.drain(..) {
        let sensor = &config.subsensors[index];
        if senses(world, mob, &config, sensor, &nearby) {
            fire_named(world, mob, &sensor.event, None, "entity_sensor");
        }
    }
}

/// Whether the actors `sensor` sees now are as many as it asks for.
fn senses(
    world: &World,
    mob: Entity,
    config: &EntitySensorConfig,
    sensor: &Subsensor,
    nearby: &Nearby,
) -> bool {
    if sensor
        .maximum
        .is_some_and(|maximum| maximum < sensor.minimum)
    {
        return false;
    }
    let (Some(feet), Some(body)) = (
        world.get::<Position>(mob).map(|position| position.0),
        world.get::<PhysicsBody>(mob),
    ) else {
        return false;
    };
    let feet = feet + DVec3::Y * sensor.y_offset;
    let area = if config.relative_range {
        Aabb::from_feet(feet, body.width, body.height).inflate(sensor.range)
    } else {
        Aabb::new(feet - sensor.range, feet + sensor.range)
    };
    let minimum_only = sensor.maximum.is_none() && !sensor.require_all;
    if minimum_only && sensor.minimum == 0 {
        return true;
    }
    let centre = (area.min + area.max) / 2.0;
    let reach = (area.max - area.min).length() / 2.0 + PLAYER_BOX_HEIGHT;
    let seen_players = nearby
        .players_within(centre, reach)
        .filter(|player| {
            area.intersects(&Aabb::from_feet(
                player.feet,
                PLAYER_BOX_WIDTH,
                PLAYER_BOX_HEIGHT,
            ))
        })
        .map(|player| player.entity);
    let seen_mobs = (!config.players_only)
        .then(|| nearby.mobs_in(area))
        .into_iter()
        .flatten()
        .map(|seen| seen.entity)
        .filter(|&seen| seen != mob);
    let mut passed = 0;
    for other in seen_players.chain(seen_mobs) {
        let passes = sensor.filter.evaluate(&MobFacts {
            world,
            entity: mob,
            other: Some(other),
        });
        if passes {
            passed += 1;
            if sensor.maximum.is_some_and(|maximum| passed > maximum) {
                return false;
            }
            if minimum_only && passed >= sensor.minimum {
                return true;
            }
        } else if sensor.require_all {
            return false;
        }
    }
    passed >= sensor.minimum
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::mob::components::SelfEvent;
    use crate::registry::collision::OVERLAP_TESTS;
    use unastar_rules::filter::Filter;

    #[test]
    fn decided_sensor_work_budget() {
        let mut world = World::new();
        let mob = world
            .spawn((Position(DVec3::ZERO), PhysicsBody::living(0.6, 1.8)))
            .id();
        let mut nearby = Nearby::default();
        nearby.rebuild(
            std::iter::empty(),
            (0..2048).map(|_| MobView {
                entity: world.spawn_empty().id(),
                feet: DVec3::X,
                width: 0.6,
                height: 1.8,
                baby: false,
                in_love: false,
                dead: false,
            }),
        );
        let mut config = EntitySensorConfig {
            players_only: false,
            relative_range: false,
            subsensors: [].into(),
        };
        let mut sensor = Subsensor {
            event: SelfEvent("seen".into()),
            filter: Filter::always(),
            range: DVec3::splat(3.0),
            y_offset: 0.0,
            minimum: 2,
            maximum: None,
            require_all: false,
            interval: 1,
        };
        let check = |config: &EntitySensorConfig, sensor: &Subsensor, expected, visits| {
            OVERLAP_TESTS.set(0);
            assert_eq!(senses(&world, mob, config, sensor, &nearby), expected);
            assert_eq!(OVERLAP_TESTS.get(), visits);
        };
        check(&config, &sensor, true, 2);
        sensor.maximum = Some(2);
        check(&config, &sensor, false, 3);
        sensor.maximum = Some(2048);
        check(&config, &sensor, true, 2048);
        sensor.minimum = 0;
        sensor.maximum = None;
        sensor.require_all = true;
        sensor.filter = Filter::never();
        check(&config, &sensor, false, 1);
        config.players_only = true;
        check(&config, &sensor, true, 0);
        config.players_only = false;
        sensor.minimum = 1;
        sensor.maximum = Some(0);
        sensor.require_all = false;
        check(&config, &sensor, false, 0);
    }
}
