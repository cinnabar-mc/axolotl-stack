//! Taking turns: a search that every mob repeats is spread over the ticks by
//! actor id, so mobs loaded together do not all search in the same tick.

use bevy_ecs::prelude::*;

use crate::entity::components::RuntimeId;

/// The first tick from `tick` on that is `actor`'s turn at something each
/// actor does once in `every` ticks.
pub(super) fn next_turn(world: &World, actor: Entity, tick: u64, every: u64) -> u64 {
    let id = world.get::<RuntimeId>(actor).map_or(0, |id| id.0 as u64);
    tick + (every - id.wrapping_add(tick) % every) % every
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A thousand actors loaded together: each has one turn in ten ticks,
    /// and every tick has a tenth of them.
    #[test]
    fn actors_loaded_together_take_turns() {
        let mut world = World::new();
        let mut share = [0; 10];
        for id in 0..1000 {
            let actor = world.spawn(RuntimeId(100_000 + id)).id();
            let turn = next_turn(&world, actor, 503, 10);
            share[(turn - 503) as usize] += 1;
            assert_eq!(next_turn(&world, actor, turn, 10), turn);
            assert_eq!(next_turn(&world, actor, turn + 1, 10), turn + 10);
        }
        assert_eq!(share, [100; 10]);
    }
}
