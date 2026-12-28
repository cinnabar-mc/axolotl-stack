//! `minecraft:looked_at` (compiled in `mob::components::looked_at`): the
//! enderman's stare, measured on BDS 1.26.51 (`sweep.py enderman`,
//! `docs/research/enderman-bds-1.26.51.md`), and the creaking's, measured on 1.26.71
//! (`docs/research/trial-mobs-bds-1.26.71.md`).
//!
//! Native rules:
//! - Every tick, a mob that may scan (with `once_and_stop_scanning`, one
//!   without a target) looks for a player within the search radius
//!   (its eye to the look-at point) that a hostile mob could target (not creative or
//!   spectator, and not on Peaceful),
//!   that passes the filter (`other` is the player) and looks at it. A creaking
//!   stands still for any of them, also for one twenty blocks off while a nearer one looks
//!   away. An enderman asks only the nearest: the sweeps had one client, so that is ours
//!   ([`LookedAtConfig::any_player`]).
//! - A player looks at the mob when the angle between its view and the
//!   line from its eye to one of the mob's look-at points (2.55 up the enderman,
//!   [`LOOKED_AT_POINT_RATIO`] of its height; the head, the middle and half a block over
//!   the feet of the creaking) is inside a cone and no block hides the point. The
//!   enderman's cone narrows with the distance ([`in_view`]), the creaking's 60 degrees to
//!   each side do not.
//! - What hides the enderman is any collision box. A creaking's `collision_for_camera`
//!   looks through some blocks that have one ([`CameraView`]).
//! - A player that keeps looking for the minimum duration becomes the
//!   target, as if a target goal chose it: `TARGET`, `on_target_acquired`
//!   and `mob.warning`; with it the mob plays `stare` at its eye, one tick
//!   later, with `mob.warning`. A break in the look starts the count again.
//! - The creaking fires an event with every scan that finds a player looking at it, or
//!   none, and plays `stare` with each that finds one. `looked_at_cooldown` 0.1 has it
//!   scan every third tick then: the ticks between two scans, not from one to the other.
//!
//! The sight lines are bounded: a player's view is asked before its line, and only
//! players in reach are asked.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use unastar_data::actor_components::body::LookedAtSetTarget;

use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{PhysicsBody, Player, Position, Rotation};
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::sensing::can_see;
use crate::entity::mob::components::LookedAtConfig;
use crate::entity::mob::events::{MobFacts, fire_named};
use crate::entity::mob::life::anger::head;
use crate::entity::mob::net::sound::{play_level_sound, queue_synced_sound};
use crate::entity::mob::state::{AttackTarget, Dead};
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::world::chunk::blocks::AIR;

/// The player a mob sees looking at it, and since which tick.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct LookedAtBy {
    pub player: Entity,
    pub since: u64,
}

/// The mob found a player looking at it and scans again on this tick
/// (`looked_at_cooldown`).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct LookedAtRest(u64);

/// Whether a view along `view` (a unit vector) from `eye` takes in `point`:
/// the angle between them stays inside a cone whose `1 - cos` is
/// `slack / distance`, `slack` being the `1 - cos` of half the field of view
/// (BDS 1.26.51, 26 degrees: from 4 to 32 blocks every look fits
/// 0.02528 < slack < 0.02607 aiming at 2.55 up the enderman, and
/// `1 - cos(13°)` is 0.02563).
pub fn in_view(eye: DVec3, view: DVec3, point: DVec3, slack: f64) -> bool {
    let to = point - eye;
    let distance = to.length();
    if distance <= f64::EPSILON {
        return true;
    }
    1.0 - view.dot(to / distance) < slack / distance
}

/// [`in_view`] for a cone as wide at every distance.
fn in_even_view(eye: DVec3, view: DVec3, point: DVec3, slack: f64) -> bool {
    let to = point - eye;
    to.length_squared() <= f64::EPSILON || 1.0 - view.dot(to.normalize()) < slack
}

/// The unit view vector of a rotation (degrees; Bedrock yaw 0 looks +z).
pub fn view_vector(rotation: &Rotation) -> DVec3 {
    let yaw = f64::from(rotation.yaw).to_radians();
    let pitch = f64::from(rotation.pitch).to_radians();
    DVec3::new(
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    )
}

/// The mobs a looked-at scan visits: living ones.
type LivingMob = (With<MobKind>, Without<Dead>);

/// System (exclusive, `EntityLogicSet`): mobs notice the players looking
/// at them.
pub fn tick_looked_at(
    world: &mut World,
    mobs: &mut QueryState<(Entity, &LookedAtConfig), LivingMob>,
    players: &mut QueryState<(Entity, &Position, &Rotation), With<Player>>,
    mut scanning: Local<Vec<(Entity, LookedAtConfig)>>,
    mut noticed: Local<Vec<(Entity, LookedAtConfig, Option<Entity>)>>,
) {
    let now = world.resource::<TickCounter>().current;
    scanning.extend(
        mobs.iter(world)
            .map(|(entity, config)| (entity, config.clone())),
    );
    for (mob, config) in scanning.drain(..) {
        if world
            .get::<LookedAtRest>(mob)
            .is_some_and(|rest| now < rest.0)
        {
            continue;
        }
        let stopped = config.set_target == LookedAtSetTarget::OnceAndStopScanning
            && world.get::<AttackTarget>(mob).is_some();
        let watcher = if stopped {
            None
        } else {
            looking_player(world, mob, &config, players)
        };
        let previous = world.get::<LookedAtBy>(mob).copied();
        let Some(player) = watcher else {
            if previous.is_some() {
                world.entity_mut(mob).remove::<LookedAtBy>();
            }
            if !stopped && config.on_not_looked_at.is_some() {
                noticed.push((mob, config, None));
            }
            continue;
        };
        if config.min_ticks == 0 {
            noticed.push((mob, config, Some(player)));
            continue;
        }
        let since = match previous {
            Some(seen) if seen.player == player => seen.since,
            _ => {
                world
                    .entity_mut(mob)
                    .insert(LookedAtBy { player, since: now });
                now
            }
        };
        if now - since >= u64::from(config.min_ticks) {
            noticed.push((mob, config, Some(player)));
        }
    }
    for (mob, config, player) in noticed.drain(..) {
        let Some(player) = player else {
            if let Some(event) = &config.on_not_looked_at {
                fire_named(world, mob, event, None, "looked_at");
            }
            continue;
        };
        world.entity_mut(mob).remove::<LookedAtBy>();
        let provoked = config.set_target != LookedAtSetTarget::Never
            && world.get::<AttackTarget>(mob).is_none()
            && crate::entity::mob::ai::provoke(world, mob, player);
        if let Some(eye) = head(world, mob) {
            if config.on_looked_at.is_some() {
                play_level_sound(world, Some(mob), eye, "stare", -1);
            } else if provoked {
                queue_synced_sound(world, Some(mob), eye, "stare", -1);
            }
        }
        if let Some(event) = &config.on_looked_at {
            fire_named(world, mob, event, None, "looked_at");
        }
        let (least, most) = config.rest_ticks;
        if most > 0 {
            let rest = world
                .get_resource_or_init::<EntityRandom>()
                .0
                .gen_range(least..=most.max(least));
            world
                .entity_mut(mob)
                .insert(LookedAtRest(now + u64::from(rest) + 1));
        }
    }
}

/// The world as `collision_for_camera` has it: some blocks a mob stands on are not there.
struct CameraView<'a>(&'a World);

impl BlockSource for CameraView<'_> {
    fn block_at(&self, pos: IVec3) -> Option<u32> {
        let state = self.0.block_at(pos)?;
        let clear = self
            .registry()
            .get_by_runtime_id(state)
            .is_some_and(|block| camera_passes(&block.string_id));
        Some(if clear { *AIR } else { state })
    }

    fn registry(&self) -> &BlockRegistry {
        self.0.registry()
    }
}

/// Whether a camera, and with it the look at a creaking, passes through a block that has a
/// collision box.
fn camera_passes(block: &str) -> bool {
    CAMERA_PASSES.iter().any(|kind| block.ends_with(kind))
}

/// The kinds of them, by the end of their names: all blocks of BDS 1.26.71 were asked, and
/// what else lets a look by does so by its shape.
const CAMERA_PASSES: [&str; 4] = ["glass", "glass_pane", "_bars", "copper_grate"];

/// The player looking at `mob` of those it may scan: the nearest who does, or the nearest
/// of all if that one does ([`LookedAtConfig::any_player`]).
fn looking_player(
    world: &World,
    mob: Entity,
    config: &LookedAtConfig,
    players: &mut QueryState<(Entity, &Position, &Rotation), With<Player>>,
) -> Option<Entity> {
    let feet = world.get::<Position>(mob)?.0;
    let height = world.get::<PhysicsBody>(mob)?.height;
    let eye = config.points.first()?.at(feet, height);
    let looks = |&(_, player_eye, rotation): &(Entity, DVec3, Rotation)| {
        let view = view_vector(&rotation);
        let mut points = config.points.iter().map(|point| point.at(feet, height));
        points.any(|point| {
            if config.narrows {
                in_view(player_eye, view, point, config.cone_slack)
                    && can_see(world, player_eye, point)
            } else {
                in_even_view(player_eye, view, point, config.cone_slack)
                    && can_see(&CameraView(world), player_eye, point)
            }
        })
    };
    players
        .iter(world)
        .map(|(player, position, rotation)| (player, position.0, *rotation))
        .filter(|(_, player_eye, _)| player_eye.distance(eye) <= config.search_radius)
        .filter(|(player, _, _)| !crate::entity::mob::ai::untargetable_player(world, *player))
        .filter(|(player, _, _)| {
            config.filter.as_ref().is_none_or(|filter| {
                filter.evaluate(&MobFacts {
                    world,
                    entity: mob,
                    other: Some(*player),
                })
            })
        })
        .filter(|player| !config.any_player || looks(player))
        .min_by(|a, b| {
            a.1.distance_squared(eye)
                .total_cmp(&b.1.distance_squared(eye))
        })
        .filter(|player| config.any_player || looks(player))
        .map(|(player, _, _)| player)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde::Deserialize;

    use super::*;

    /// A column of one block on the third block from the origin along +z, else air.
    struct Column(u32);

    impl BlockSource for Column {
        fn block_at(&self, pos: IVec3) -> Option<u32> {
            let there = pos.x == 0 && pos.z == 3 && (0..4).contains(&pos.y);
            Some(if there { self.0 } else { *AIR })
        }

        fn registry(&self) -> &BlockRegistry {
            BlockRegistry::vanilla()
        }
    }

    #[derive(Deserialize)]
    struct Recorded {
        #[serde(rename = "camera passes")]
        passes: Vec<String>,
        #[serde(rename = "camera stops")]
        stops: Vec<String>,
        /// Those that do either, by how they stand.
        #[serde(rename = "camera by state")]
        by_state: BTreeMap<String, serde_json::Value>,
    }

    /// Through a column of each block of the game a creaking feels a player's look, or does
    /// not, as on BDS 1.26.71. Up to one in fifty may differ: how a block stands by default
    /// and how fine its box is decide for the thin ones.
    #[test]
    fn a_camera_looks_through_the_blocks_of_bds() {
        let text = include_str!("../testdata/bds-1.26.71-creaking.json");
        let recorded: Recorded = serde_json::from_str(text).unwrap();
        assert!(recorded.passes.len() > 150 && recorded.stops.len() > 700);
        assert!(!recorded.by_state.is_empty());
        let eye = DVec3::new(0.5, 1.62, 0.5);
        let points = [2.7 * 0.85, 2.7 * 0.5, 0.5].map(|up| DVec3::new(0.5, up, 5.5));
        let passes = recorded.passes.iter().map(|name| (name, true));
        let stops = recorded.stops.iter().map(|name| (name, false));
        let (mut asked, mut differ) = (0, Vec::new());
        for (name, bds) in passes.chain(stops) {
            let id = format!("minecraft:{name}");
            let Some(block) = BlockRegistry::vanilla().get_by_name(&id) else {
                continue;
            };
            let there = Column(block.default_state_id);
            let clear = camera_passes(&id);
            let ours = clear || points.iter().any(|&point| can_see(&there, eye, point));
            assert!(!clear || bds, "{name} hides on BDS");
            asked += 1;
            if ours != bds {
                differ.push(name);
            }
        }
        assert!(asked > 900, "{asked}");
        assert!(
            differ.len() * 50 <= asked,
            "{} of {asked}: {differ:?}",
            differ.len()
        );
    }
}
