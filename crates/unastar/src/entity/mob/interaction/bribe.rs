//! `minecraft:bribeable` (the dolphin): one of its items, given by a player,
//! is fed to the mob, which is then bribed (`BRIBED`) and takes no other for
//! `bribe_cooldown`. What a bribed dolphin does, leading to a shipwreck
//! (`behavior.find_underwater_treasure`), needs structure positions this
//! server does not keep. Provisional: that the bribe ends with the cooldown.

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
