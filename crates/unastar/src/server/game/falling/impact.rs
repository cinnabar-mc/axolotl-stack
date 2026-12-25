//! What falling anvils and spikes do to the actors they land on, and to the
//! anvil itself.
//!
//! Not measured on BDS 1.26.51 yet: the numbers are Java Edition's, which the
//! public references give for Bedrock Edition too (`docs/parity`,
//! `world.falling_blocks`, lists them as provisional). A block hurts every
//! living actor its box touches where it lands, once: the blocks it fell after
//! the first, rounded up, times what it deals a block, at most [`MAX_DAMAGE`].

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_data::stations::{Worn, worn_anvil};

use crate::entity::EntityRandom;
use crate::entity::components::{GameMode, PhysicsBody, Player, Position};
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::{Hit, hurt_mob};
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::state::Dead;
use crate::entity::player_life::hurt::hurt_player;
use crate::registry::block::BlockEntry;
use crate::registry::collision::Aabb;
use crate::server::game::types::BlockRegistryResource;

/// The most one falling block deals.
const MAX_DAMAGE: f32 = 40.0;
/// What an anvil deals for each block it falls.
const ANVIL_DAMAGE: f32 = 2.0;
/// The least a spike deals for each block it falls; one longer than this deals
/// its length.
const SPIKE_DAMAGE: u32 = 6;
/// The chance an anvil wears when it hurts, and what each block adds to it.
const ANVIL_WEAR: f32 = 0.05;

/// The harm a falling block does where it lands.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub(crate) struct Impact {
    /// The height it began to fall from.
    from: f64,
    /// What it deals for each block it fell.
    per_block: f32,
    cause: ActorDamageCause,
}

impl Impact {
    /// The impact of `entry` falling from `pos`: that of an anvil, if it is one.
    pub(crate) fn of_anvil(entry: &BlockEntry, pos: IVec3) -> Option<Self> {
        worn_anvil(&entry.string_id).map(|_| Self {
            from: f64::from(pos.y),
            per_block: ANVIL_DAMAGE,
            cause: ActorDamageCause::Anvil,
        })
    }

    /// The impact of the tip of a hanging spike `length` blocks long that
    /// falls from `pos`.
    pub(crate) fn of_spike(length: u32, pos: IVec3) -> Self {
        Self {
            from: f64::from(pos.y),
            per_block: length.max(SPIKE_DAMAGE) as f32,
            cause: ActorDamageCause::Stalactite,
        }
    }

    /// The same fall seen from `up` blocks higher, as on the other side of a portal.
    pub(crate) fn moved(self, up: f64) -> Self {
        Self {
            from: self.from + up,
            ..self
        }
    }

    /// The height it began to fall from and what it deals for each block, for
    /// its saved record.
    pub(crate) fn saved(&self) -> (f64, f32) {
        (self.from, self.per_block)
    }

    /// The impact of a loaded `entry` that has fallen from the height `from`.
    pub(crate) fn restored(entry: &BlockEntry, from: f64, per_block: f32) -> Self {
        let cause = if worn_anvil(&entry.string_id).is_some() {
            ActorDamageCause::Anvil
        } else {
            ActorDamageCause::Stalactite
        };
        Self {
            from,
            per_block: per_block.clamp(0.0, MAX_DAMAGE),
            cause,
        }
    }
}

/// The block `state` came down at `feet` with `impact`: hurt who stands there.
/// Returns the block that is left of it, a worn one for some anvils and `None`
/// when that broke it.
pub(super) fn land(world: &mut World, impact: Impact, feet: DVec3, state: u32) -> Option<u32> {
    // The first block is free, and a fraction counts as a whole one.
    let blocks = (impact.from - feet.y - 1.0).ceil();
    if blocks <= 0.0 {
        return Some(state);
    }
    let damage = (blocks as f32 * impact.per_block).floor().min(MAX_DAMAGE);
    let body = PhysicsBody::FALLING_BLOCK;
    let under = Aabb::from_feet(feet, body.width, body.height);
    for (target, is_player) in living(world, &under) {
        let hit = Hit {
            damage,
            cause: impact.cause,
            attacker: None,
            by_player: false,
            knockback_from: None,
            knockback_power: KnockbackPower::DEFAULT,
        };
        if is_player {
            hurt_player(world, target, &hit);
        } else {
            hurt_mob(world, target, hit);
        }
    }
    let wear = ANVIL_WEAR + blocks as f32 * ANVIL_WEAR;
    let wears = impact.cause == ActorDamageCause::Anvil
        && world
            .get_resource_or_init::<EntityRandom>()
            .0
            .r#gen::<f32>()
            < wear;
    if wears {
        worn(world, state)
    } else {
        Some(state)
    }
}

/// The living actors whose box touches `area`, and whether each is a player.
fn living(world: &mut World, area: &Aabb) -> Vec<(Entity, bool)> {
    use crate::entity::mob::constants::{PLAYER_BOX_HEIGHT, PLAYER_BOX_WIDTH};
    let mut out = Vec::new();
    let mut mobs =
        world.query_filtered::<(Entity, &Position, &PhysicsBody), (With<MobKind>, Without<Dead>)>();
    for (mob, position, body) in mobs.iter(world) {
        if Aabb::from_feet(position.0, body.width, body.height).intersects(area) {
            out.push((mob, false));
        }
    }
    let mut players = world
        .query_filtered::<(Entity, &Position, Option<&GameMode>), (With<Player>, Without<Dead>)>();
    for (player, position, mode) in players.iter(world) {
        let feet = position.0 - DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT;
        if mode.is_none_or(GameMode::allows_damage)
            && Aabb::from_feet(feet, PLAYER_BOX_WIDTH, PLAYER_BOX_HEIGHT).intersects(area)
        {
            out.push((player, true));
        }
    }
    out
}

/// The anvil `state` one stage more worn, facing the same way; `None` when
/// that was its last.
fn worn(world: &World, state: u32) -> Option<u32> {
    let registry = &world.get_resource::<BlockRegistryResource>()?.0;
    let anvil = registry.get_by_runtime_id(state)?;
    match worn_anvil(&anvil.string_id) {
        Some(Worn::Broken) => None,
        Some(Worn::Damaged(next)) => Some(registry.get_by_name(next)?.state_like(anvil, state)),
        None => Some(state),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::registry::BlockRegistry;
    use crate::registry::block::StateValue;

    /// An anvil wears more often the farther it fell, keeps facing the same
    /// way, and a damaged one breaks.
    #[test]
    fn a_falling_anvil_wears_by_the_blocks_it_fell() {
        const FACING: &str = "minecraft:cardinal_direction";
        const ROLLS: u32 = 4_000;
        let registry = BlockRegistry::vanilla();
        let mut world = World::new();
        world.insert_resource(BlockRegistryResource(Arc::new(registry.clone())));
        world.insert_resource(EntityRandom::seeded(5));
        let facing_east = |name: &str| {
            let entry = registry.get_by_name(name).unwrap();
            entry
                .with_state_value(entry.default_state_id, FACING, StateValue::Str("east"))
                .unwrap()
        };
        let [anvil, chipped, damaged] = ["anvil", "chipped_anvil", "damaged_anvil"]
            .map(|n| facing_east(&format!("minecraft:{n}")));
        let mut fall = |blocks: i32, state: u32| {
            let entry = registry.get_by_runtime_id(state).unwrap();
            let impact = Impact::of_anvil(entry, IVec3::Y * blocks).unwrap();
            land(&mut world, impact, DVec3::ZERO, state)
        };
        // The first block neither hurts nor wears.
        for (blocks, chance) in [(1, 0.0), (2, 0.1), (5, 0.25), (21, 1.0)] {
            let worn = (0..ROLLS)
                .filter(|_| match fall(blocks, anvil) {
                    Some(left) if left == chipped => true,
                    left => {
                        assert_eq!(left, Some(anvil));
                        false
                    }
                })
                .count();
            let share = worn as f64 / f64::from(ROLLS);
            assert!((share - chance).abs() < 0.04, "{blocks} blocks: {share}");
        }
        assert_eq!(fall(21, chipped), Some(damaged));
        assert_eq!(fall(21, damaged), None);
    }
}
