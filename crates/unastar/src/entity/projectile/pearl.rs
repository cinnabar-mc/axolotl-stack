//! Ender pearls (`on_hit.teleport_owner`): the player who threw one lands
//! where it hits.
//!
//! Measured on BDS 1.26.51 (a survival throw,
//! `item_use/testdata/bds-ender-pearl.jsonl`, and the creative throw of
//! `bds-throwables.jsonl`, both replayed by the item use tests): in the tick
//! of the hit the viewers get `LevelEvent` 2013 there, the thrower is moved
//! there (`MovePlayer`, the pearl as the source), `LevelEvent` 1032 plays at
//! its eyes before and after, and the landing hurts it for 5 as a fall, which
//! a creative player ignores.
//!
//! Those pearls landed on open floor. One that hits a wall or a ceiling
//! would put the player inside it: [`standing_room`] moves the landing just
//! out of the blocks, or refuses it. The dead, the disconnected and
//! spectators stay where they are, and so does a player who died since the
//! throw ([`forget_thrower`]).

use bevy_ecs::prelude::*;
use glam::DVec3;
use unastar_data::actor_components::body::ActorDamageCause;

use super::{ProjectileConfig, ProjectileFlight};
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{GameMode, Health, PlayerSession, Position};
use crate::entity::mob::combat::Hit;
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::constants::{PLAYER_BOX_HEIGHT, PLAYER_BOX_WIDTH};
use crate::entity::mob::net::sound::level_event;
use crate::entity::player_life::Dead;
use crate::entity::player_life::environment::PlayerFall;
use crate::entity::player_life::hurt_player;
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::collides_with_blocks;
use crate::item::cooldown::Cooldown;
use crate::registry::collision::Aabb;
use crate::server::game::item_use::{TeleportCause, teleport};
use crate::world::chunk::MIN_Y;

/// `LevelEvent` of the particles where a pearl landed its thrower (data 0).
const PEARL_LANDED: i32 = 2013;
/// `LevelEvent` of the teleport's sound, at the eyes before and after.
const PEARL_TELEPORT_SOUND: i32 = 1032;
/// What the landing hurts.
const PEARL_DAMAGE: f32 = 5.0;
/// Kept between the player's box and the block it is moved out of.
const CLEARANCE: f64 = 1.0e-3;
/// How deep a box may reach into a block by rounding alone.
const ROUNDING: f64 = 1.0e-6;

/// The ender pearl's use cooldown (BDS 1.26.51: `PlayerStartItemCooldown`
/// `minecraft:ender_pearl`, 20 ticks, in creative too). Its item has no
/// `minecraft:cooldown` component to read it from.
pub(super) fn cooldown() -> Cooldown {
    Cooldown {
        category: "minecraft:ender_pearl".into(),
        ticks: 20,
        attack: false,
    }
}

/// Whether a pearl still moves `player`.
fn can_follow(world: &World, player: Entity) -> bool {
    world.get::<PlayerSession>(player).is_some()
        && world.get::<Dead>(player).is_none()
        && world
            .get::<Health>(player)
            .is_some_and(|health| !health.is_dead())
        && world.get::<GameMode>(player) != Some(&GameMode::Spectator)
}

/// `teleport_owner`: land `player`, who threw the pearl, where it hit.
pub(super) fn teleport_owner(world: &mut World, player: Entity, at: DVec3) {
    if !can_follow(world, player) {
        return;
    }
    let (Some(from), Some(feet)) = (
        world.get::<Position>(player).map(|eyes| eyes.0),
        standing_room(world, at),
    ) else {
        return;
    };
    level_event(world, at, PEARL_LANDED, 0);
    teleport(world, player, feet, TeleportCause::Projectile);
    level_event(world, from, PEARL_TELEPORT_SOUND, 0);
    level_event(
        world,
        feet + DVec3::Y * PLAYER_EYE_HEIGHT,
        PEARL_TELEPORT_SOUND,
        0,
    );
    // The fall it was in ends here: only the pearl's own damage counts.
    if let Some(mut fall) = world.get_mut::<PlayerFall>(player) {
        *fall = PlayerFall::default();
    }
    hurt_player(
        world,
        player,
        &Hit {
            damage: PEARL_DAMAGE,
            cause: ActorDamageCause::Fall,
            attacker: None,
            by_player: false,
            knockback_from: None,
            knockback_power: KnockbackPower::DEFAULT,
        },
    );
}

/// Where the feet of a player landing at `at` go: there, or the shortest way
/// (half its width sideways, its height down) out of the blocks its box would
/// reach into. `None` without room for it, below the world, or where the
/// column is not loaded.
fn standing_room(world: &World, at: DVec3) -> Option<DVec3> {
    let floor = f64::from(MIN_Y);
    if !at.is_finite() || at.y < floor || world.block_at(at.floor().as_ivec3()).is_none() {
        return None;
    }
    let half = PLAYER_BOX_WIDTH / 2.0 + CLEARANCE;
    let mut nearest: Option<(f64, DVec3)> = None;
    for down in [0.0, PLAYER_BOX_HEIGHT + CLEARANCE] {
        for x in [0.0, -half, half] {
            for z in [0.0, -half, half] {
                let offset = DVec3::new(x, -down, z);
                let distance = offset.length_squared();
                let feet = at + offset;
                if feet.y < floor || nearest.is_some_and(|(best, _)| best <= distance) {
                    continue;
                }
                let body = Aabb::from_feet(feet, PLAYER_BOX_WIDTH, PLAYER_BOX_HEIGHT)
                    .inflate(DVec3::splat(-ROUNDING));
                if !collides_with_blocks(world, body) {
                    nearest = Some((distance, feet));
                }
            }
        }
    }
    nearest.map(|(_, feet)| feet)
}

/// `player` died: the pearls it threw no longer take it along, also once it
/// has respawned.
pub(crate) fn forget_thrower(world: &mut World, player: Entity) {
    let mut pearls = world.query::<(&ProjectileConfig, &mut ProjectileFlight)>();
    for (config, mut flight) in pearls.iter_mut(world) {
        if config.0.teleport_owner && flight.owner == Some(player) {
            flight.owner = None;
        }
    }
}
