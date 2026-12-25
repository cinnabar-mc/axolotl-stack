//! The dried ghast: a waterlogged one becomes a ghastling.
//!
//! A random tick starts a wait of [`STAGE_TICKS`], after which a waterlogged
//! block is one `rehydration_level` further, and a dry one that had started one
//! back. A waterlogged block at the last level leaves a ghastling in the water
//! that looks where the block did. So each of the four stages takes the wait and
//! the random tick before it: about 5.3 minutes.
//!
//! The times are the Minecraft Wiki's for both editions, the drying too; not
//! measured on BDS. A wait is not saved: after a restart the next random tick
//! starts it anew, so what is lost is at most one stage's.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};

use super::block_use::{is_scheduled, schedule};
use super::blocks::set_block;
use crate::entity::mob::net::sound::play_level_sound;
use crate::entity::mob::state::Persistent;
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::entity::systems::{BlockSource, LayeredBlocks};
use crate::registry::block::{BlockEntry, BlockId, LiquidKind, StateValue};

const LEVEL: &str = "rehydration_level";
const FACING: &str = "minecraft:cardinal_direction";
/// The last level: smiling.
const HYDRATED: i32 = 3;
/// Ticks from a random tick to the change it started.
const STAGE_TICKS: u64 = 5000;

fn waterlogged(world: &World, pos: IVec3) -> bool {
    world
        .second_layer_at(pos)
        .and_then(|layer| world.registry().liquid_state(layer))
        .is_some_and(|liquid| liquid.kind == LiquidKind::Water)
}

fn level(entry: &BlockEntry, state: u32) -> i32 {
    match entry.state_value(state, LEVEL) {
        Some(StateValue::Int(level)) => level,
        _ => 0,
    }
}

/// The yaw the block looks along.
fn yaw(entry: &BlockEntry, state: u32) -> f32 {
    match entry.state_value(state, FACING) {
        Some(StateValue::Str(way)) => match way {
            "west" => 90.0,
            "north" => 180.0,
            "east" => -90.0,
            _ => 0.0,
        },
        _ => 0.0,
    }
}

/// The random tick of the dried ghast `state` at `pos`.
pub(super) fn random_tick(world: &mut World, pos: IVec3, state: u32) {
    let wet = world
        .registry()
        .get_by_runtime_id(state)
        .is_some_and(|entry| level(entry, state) > 0);
    if (wet || waterlogged(world, pos)) && !is_scheduled(world, pos) {
        schedule(world, pos, STAGE_TICKS);
    }
}

/// The change a random tick started is due. Whether the block is a dried ghast.
pub(super) fn check(world: &mut World, pos: IVec3, entry: &BlockEntry, state: u32) -> bool {
    if entry.block_id() != BlockId::DRIED_GHAST {
        return false;
    }
    let level = level(entry, state);
    let next = if !waterlogged(world, pos) {
        level - 1
    } else if level < HYDRATED {
        level + 1
    } else {
        hatch(world, pos, yaw(entry, state));
        return true;
    };
    if next >= 0
        && let Some(next) = entry.with_state_value(state, LEVEL, StateValue::Int(next))
    {
        set_block(world, pos, next, false);
        super::blocks::together::tell(world);
        let data = super::types::block_network_ids(world).to_wire(next) as i32;
        play_level_sound(world, None, middle(pos), "state_change", data);
    }
    true
}

fn middle(pos: IVec3) -> DVec3 {
    pos.as_dvec3() + DVec3::splat(0.5)
}

/// The block at `pos` is a ghastling from now on. It never despawns: it was
/// made, not found.
fn hatch(world: &mut World, pos: IVec3, yaw: f32) {
    let feet = pos.as_dvec3() + DVec3::new(0.5, 0.0, 0.5);
    match spawn_mob(world, "minecraft:happy_ghast", feet, yaw, SpawnCause::Born) {
        Ok(ghastling) => {
            world.entity_mut(ghastling).insert(Persistent);
            if let Some(air) = world.registry().default_state_id_by_name("minecraft:air") {
                set_block(world, pos, air, false);
                super::blocks::together::tell(world);
            }
            play_level_sound(world, Some(ghastling), middle(pos), "spawn", -1);
        }
        // The block stays, and tries again.
        Err(error) => tracing::warn!(%error, "a dried ghast could not become a ghastling"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::exec::test_support::Harness;
    use crate::entity::definition::flags::ActorFlags;
    use crate::entity::mob::life::happy_ghast::HappyGhast;
    use crate::server::game::block_use::tick_scheduled_blocks;
    use crate::server::game::random_ticks::{self, Live};
    use crate::world::chunk::blocks::get_block_id;

    const POS: IVec3 = IVec3::new(2, 64, 2);

    /// A fresh dried ghast at [`POS`], waterlogged when `wet`.
    fn place(world: &mut World, wet: bool) {
        let around = if wet {
            "minecraft:water"
        } else {
            "minecraft:air"
        };
        // Air alone would leave the water of the block before.
        for name in ["minecraft:stone", around, "minecraft:dried_ghast"] {
            set_block(world, POS, get_block_id(name), false);
        }
        assert_eq!(waterlogged(world, POS), wet);
    }

    /// The level of the dried ghast at [`POS`], if it is one.
    fn found(world: &World) -> Option<i32> {
        let state = world.block_at(POS).unwrap();
        let entry = world.registry().get_by_runtime_id(state).unwrap();
        (entry.block_id() == BlockId::DRIED_GHAST).then(|| level(entry, state))
    }

    /// The time of one stage, with a random tick every 1,000 ticks.
    fn stage(world: &mut World) {
        for tick in 0..STAGE_TICKS {
            if tick % 1_000 == 0 {
                let state = world.block_at(POS).unwrap();
                let mut rng = crate::entity::EntityRandom::seeded(1).0;
                random_ticks::random_tick(&mut Live(world), POS, state, &mut rng);
            }
            tick_scheduled_blocks(world);
        }
    }

    fn ghasts(world: &mut World) -> Vec<Entity> {
        let mut ghasts = world.query_filtered::<Entity, With<HappyGhast>>();
        ghasts.iter(world).collect()
    }

    #[test]
    fn a_dried_ghast_becomes_a_ghastling_in_water() {
        let mut h = Harness::new();
        let world = h.world();
        place(world, false);
        stage(world);
        assert_eq!(found(world), Some(0), "a dry one stays dry");

        place(world, true);
        for expected in 1..=HYDRATED {
            stage(world);
            assert_eq!(found(world), Some(expected));
        }
        assert!(ghasts(world).is_empty());
        stage(world);
        assert_eq!(world.block_at(POS), Some(get_block_id("minecraft:water")));
        let born = ghasts(world);
        assert_eq!(born.len(), 1, "one ghastling, and the block is gone");
        let flags = world.get::<ActorFlags>(born[0]).unwrap();
        assert!(flags.get(jolyne::valentine::actor_flags::BABY).unwrap());
        assert!(world.get::<Persistent>(born[0]).is_some());
    }

    /// Out of the water it goes back a stage in the same time.
    #[test]
    fn a_dried_ghast_out_of_water_dries_again() {
        let mut h = Harness::new();
        let world = h.world();
        place(world, true);
        stage(world);
        let state = world.block_at(POS).unwrap();
        for state in [get_block_id("minecraft:stone"), state] {
            set_block(world, POS, state, false);
        }
        assert_eq!((found(world), waterlogged(world, POS)), (Some(1), false));
        stage(world);
        assert_eq!(found(world), Some(0));
        stage(world);
        assert_eq!(found(world), Some(0));
    }
}
