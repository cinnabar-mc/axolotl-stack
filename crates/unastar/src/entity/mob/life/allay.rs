//! What the allay class does natively, besides its definition.
//!
//! - It heals 1 health every [`HEAL_TICKS`] ticks.
//! - While it holds an item it carries the `USINGITEM` flag, which its
//!   definition's ambient sound asks about (`query.is_using_item`).
//! - Two allays come of one that dances and gets an amethyst shard
//!   (`mob::interaction::handover`); neither may do it again for
//!   [`DUPLICATION_COOLDOWN`] ticks.
//!
//! The healing (2 a second) and the cooldown (five minutes) are the Minecraft
//! Wiki's for both editions, that it heals in steps of 1 Java Edition's. That
//! the flag means the held item is read off the definition, whose sound names
//! match the wiki's for an allay with and without one. The cooldown is saved
//! as `AllayDuplicationCooldown` (Long, ticks left), the wiki's name for BDS's
//! tag; no allay record of BDS is committed to compare with.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_flags;
use zuri_nbt::NBTTag;

use crate::ecs::resources::TickCounter;
use crate::entity::components::Health;
use crate::entity::definition::flags::ActorFlags;
use crate::entity::mob::ai::set_flag;
use crate::entity::mob::gear::mainhand;
use crate::entity::mob::persistence::ActorDecodeError;
use crate::entity::mob::state::Dead;

/// Ticks between two points of health it heals.
const HEAL_TICKS: u64 = 10;
/// Ticks before an allay can be duplicated again.
pub const DUPLICATION_COOLDOWN: u64 = 6000;

const COOLDOWN: &str = "AllayDuplicationCooldown";

/// The mob is of the allay class; it has it from its spawn on.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Allay {
    /// The first tick it can be duplicated.
    pub duplicates_at: u64,
}

fn now(world: &World) -> u64 {
    world
        .get_resource::<TickCounter>()
        .map_or(0, |tick| tick.current)
}

/// System (exclusive, `EntityLogicSet`): healing and the `USINGITEM` flag.
/// Visits only the allays.
#[allow(clippy::type_complexity)]
pub fn tick_allays(
    world: &mut World,
    allays: &mut QueryState<(Entity, &Health, &ActorFlags), (With<Allay>, Without<Dead>)>,
    mut hurt: Local<Vec<Entity>>,
    mut hands: Local<Vec<(Entity, bool)>>,
) {
    let heals = now(world).is_multiple_of(HEAL_TICKS);
    for (allay, health, flags) in allays.iter(world) {
        if heals && health.current < health.max {
            hurt.push(allay);
        }
        let holds = mainhand(world, allay).is_some();
        if flags.get(actor_flags::USINGITEM).unwrap_or(false) != holds {
            hands.push((allay, holds));
        }
    }
    for allay in hurt.drain(..) {
        if let Some(mut health) = world.get_mut::<Health>(allay) {
            health.heal(1.0);
        }
    }
    for (allay, holds) in hands.drain(..) {
        set_flag(&mut world.entity_mut(allay), actor_flags::USINGITEM, holds);
    }
}

/// The tag of an allay that cannot be duplicated yet.
pub fn save(world: &World, mob: Entity) -> Option<(&'static str, NBTTag)> {
    let allay = world.get::<Allay>(mob)?;
    let left = allay.duplicates_at.saturating_sub(now(world));
    (left > 0).then(|| {
        let left = i64::try_from(left).unwrap_or(i64::MAX);
        (COOLDOWN, NBTTag::Long(left.into()))
    })
}

/// Give a restored allay its cooldown, at most a whole one.
pub fn restore(
    world: &mut World,
    mob: Entity,
    fields: &HashMap<String, NBTTag>,
) -> Result<(), ActorDecodeError> {
    let left = match fields.get(COOLDOWN) {
        None => return Ok(()),
        Some(NBTTag::Long(left)) => u64::try_from(left.0).unwrap_or(0),
        Some(_) => {
            return Err(ActorDecodeError::WrongType {
                name: COOLDOWN,
                kind: "a Long",
            });
        }
    };
    let duplicates_at = now(world) + left.min(DUPLICATION_COOLDOWN);
    if let Some(mut allay) = world.get_mut::<Allay>(mob) {
        allay.duplicates_at = duplicates_at;
    }
    Ok(())
}
