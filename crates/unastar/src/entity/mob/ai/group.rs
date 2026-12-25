//! `minecraft:group_size`: every [`GROUP_SIZE_INTERVAL_TICKS`] a mob counts
//! the mobs around it that pass its filter, itself included, and keeps the
//! number ([`GroupSize`]) for the goals that ask whether it is outnumbered
//! (`check_if_outnumbered` of `behavior.avoid_mob_type`).
//!
//! Not measured: how often BDS counts, and what a mob without the component
//! (a baby hoglin) counts as. Here it stands alone, a group of one.

use bevy_ecs::prelude::Entity;
use glam::DVec3;

use super::goals::GoalContext;
use crate::entity::mob::components::{GroupSize, GroupSizeConfig};
use crate::entity::mob::constants::GROUP_SIZE_INTERVAL_TICKS;
use crate::entity::mob::events::MobFacts;

impl GoalContext<'_> {
    /// Count the group when it is due, or when it was never counted.
    pub(super) fn count_group(&mut self) {
        let Some(config) = self.config::<GroupSizeConfig>() else {
            return;
        };
        if self.config::<GroupSize>().is_some() && !self.on_interval(GROUP_SIZE_INTERVAL_TICKS) {
            return;
        }
        let feet = self.body.feet;
        let count = self
            .nearby
            .mobs_in(self.aabb().inflate(DVec3::splat(config.radius)))
            .filter(|mob| {
                !mob.dead
                    && mob.feet.distance_squared(feet) <= config.radius * config.radius
                    && config.filter.evaluate(&MobFacts {
                        world: self.world,
                        entity: mob.entity,
                        other: None,
                    })
            })
            .count();
        self.effects.group_size = Some(GroupSize(count as u32));
    }

    /// Whether `other`'s group is larger than the mob's own.
    pub(super) fn outnumbered_by(&self, other: Entity) -> bool {
        let size = |mob| self.world.get::<GroupSize>(mob).map_or(1, |group| group.0);
        size(other) > size(self.entity)
    }
}
