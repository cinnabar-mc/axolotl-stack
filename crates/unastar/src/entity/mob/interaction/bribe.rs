//! `minecraft:bribeable` (the dolphin): one of its items, given by a player,
//! is fed to the mob, which is then bribed (`BRIBED`) and takes no other for
//! `bribe_cooldown`. A bribed dolphin leads to a shipwreck or a ruin
//! (`behavior.find_underwater_treasure`, `mob::ai::dolphin`). Provisional: that the bribe ends with the cooldown.

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_flags;

use super::interact::{feed_event, use_held_item};
use crate::ecs::TickCounter;
use crate::entity::mob::ai::set_flag;
use crate::entity::mob::components::BribeableConfig;
use crate::item::ItemStack;

/// The mob is bribed until this tick.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Bribed(u64);

/// `player` bribes `target` with the item it holds, when that is one.
pub(super) fn bribe(world: &mut World, player: Entity, target: Entity, held: &ItemStack) -> bool {
    let Some(config) = world.get::<BribeableConfig>(target) else {
        return false;
    };
    let cooldown = u64::from(config.cooldown_ticks);
    let takes = config
        .items
        .iter()
        .any(|item| item.matches(held.item_id(), held.damage));
    if !takes || world.get::<Bribed>(target).is_some() {
        return false;
    }
    let now = world.resource::<TickCounter>().current;
    let mut mob = world.entity_mut(target);
    mob.insert(Bribed(now + cooldown));
    set_flag(&mut mob, actor_flags::BRIBED, true);
    feed_event(world, target, held);
    use_held_item(world, player, None);
    true
}

/// `BribeTime` of a mob that can be bribed, as BDS 1.26.51 saves it: the ticks its bribe
/// has left (only a 0 was seen in a record).
pub(in crate::entity::mob) const BRIBE_TIME: &str = "BribeTime";

/// The ticks left of the bribe of `mob`, 0 without one; `None` for one that takes none.
pub(in crate::entity::mob) fn time_left(world: &World, mob: Entity) -> Option<i32> {
    world.get::<BribeableConfig>(mob)?;
    let now = world
        .get_resource::<TickCounter>()
        .map_or(0, |tick| tick.current);
    let left = world
        .get::<Bribed>(mob)
        .map_or(0, |bribed| bribed.0.saturating_sub(now));
    Some(i32::try_from(left).unwrap_or(i32::MAX))
}

/// Gives a restored `mob` the `ticks` its bribe had left, a whole bribe at most.
pub(in crate::entity::mob) fn restore(world: &mut World, mob: Entity, ticks: i32) {
    let Some(config) = world.get::<BribeableConfig>(mob) else {
        return;
    };
    let ticks = u64::try_from(ticks)
        .unwrap_or(0)
        .min(u64::from(config.cooldown_ticks));
    if ticks == 0 {
        return;
    }
    let now = world
        .get_resource::<TickCounter>()
        .map_or(0, |tick| tick.current);
    let mut mob = world.entity_mut(mob);
    mob.insert(Bribed(now + ticks));
    set_flag(&mut mob, actor_flags::BRIBED, true);
}

/// System (exclusive, `EntityLogicSet`): end the bribes that ran out.
pub fn tick_bribes(
    world: &mut World,
    mobs: &mut QueryState<(Entity, &Bribed)>,
    mut over: Local<Vec<Entity>>,
) {
    let now = world.resource::<TickCounter>().current;
    over.extend(
        mobs.iter(world)
            .filter(|(_, bribed)| now >= bribed.0)
            .map(|(mob, _)| mob),
    );
    for mob in over.drain(..) {
        let mut mob = world.entity_mut(mob);
        mob.remove::<Bribed>();
        set_flag(&mut mob, actor_flags::BRIBED, false);
    }
}
