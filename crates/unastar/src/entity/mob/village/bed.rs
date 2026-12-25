//! A mob asleep in its bed (`minecraft:behavior.sleep` takes it there).
//!
//! It lies on the bed's head, `SLEEPING`, with the head's place in its actor
//! data and the bed marked as taken (`occupied_bit`), as a sleeping player's
//! is. It gets up when the bed or its mark is gone, which a player's click on
//! the bed takes away, when a player lies in it, and when it is hurt.
//!
//! Provisional: BDS's sleeping villager is not captured. Its smaller box
//! (`sleep_collider_height`, `_width`) is not applied, and the sleeper does
//! not heal.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_data_i_ds as ids;
use jolyne::valentine::actor_flags;
use jolyne::valentine::types::{
    BlockPos, DataItemEntryPayload, DataItemPosPayload, EnumsDataItemType,
};

use crate::ecs::resources::TickCounter;
use crate::entity::components::{Position, Rotation, Velocity};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::ai::set_flag;
use crate::entity::mob::state::{Dead, LastHurt};
use crate::entity::player_life::sleep;

/// How high a sleeper lies: the top of a bed.
const BED_TOP: f64 = 0.5625;

/// The mob sleeps in the bed with its head at `head` since tick `since`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Asleep {
    pub head: IVec3,
    pub since: u64,
}

/// What the sleep goal does with the bed it reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BedWork {
    LieDown(IVec3),
    GetUp,
}

pub fn finish(world: &mut World, mob: Entity, work: BedWork) {
    match work {
        BedWork::LieDown(head) => lie_down(world, mob, head),
        BedWork::GetUp => get_up(world, mob),
    }
}

fn spot(head: IVec3) -> DVec3 {
    head.as_dvec3() + DVec3::new(0.5, BED_TOP, 0.5)
}

fn lie_down(world: &mut World, mob: Entity, head: IVec3) {
    if world.get::<Dead>(mob).is_some() || world.get::<Asleep>(mob).is_some() {
        return;
    }
    let Some(yaw) = sleep::take_bed(world, head) else {
        return;
    };
    let since = world.resource::<TickCounter>().current;
    let mut sleeper = world.entity_mut(mob);
    sleeper.insert(Asleep { head, since });
    if let Some(mut rotation) = sleeper.get_mut::<Rotation>() {
        rotation.yaw = yaw;
        rotation.head_yaw = yaw;
    }
    if let Some(mut metadata) = sleeper.get_mut::<EntityMetadata>() {
        metadata.set_payload(
            ids::BED_POSITION,
            DataItemEntryPayload::DataItemPosPayload(DataItemPosPayload {
                type_: EnumsDataItemType::Pos,
                value: BlockPos {
                    x: head.x,
                    y: head.y,
                    z: head.z,
                },
            }),
        );
    }
    set_flag(&mut sleeper, actor_flags::SLEEPING, true);
    hold(world, mob, head);
}

/// `mob` gets up, if it sleeps; its bed is free again.
pub fn get_up(world: &mut World, mob: Entity) {
    let mut sleeper = world.entity_mut(mob);
    let Some(asleep) = sleeper.take::<Asleep>() else {
        return;
    };
    set_flag(&mut sleeper, actor_flags::SLEEPING, false);
    sleep::free_bed(world, asleep.head);
}

/// Keep the sleeper on its bed: nothing pushes it off.
fn hold(world: &mut World, mob: Entity, head: IVec3) {
    let place = spot(head);
    if let Some(mut position) = world.get_mut::<Position>(mob)
        && position.0 != place
    {
        position.0 = place;
    }
    if let Some(mut velocity) = world.get_mut::<Velocity>(mob)
        && velocity.0 != DVec3::ZERO
    {
        velocity.0 = DVec3::ZERO;
    }
}

/// System (exclusive, `EntityLogicSet`): sleepers stay on their beds and get
/// up when they are disturbed. Their sleep goal ends with the sleep.
pub fn tick_asleep(
    world: &mut World,
    sleepers: &mut QueryState<(Entity, &Asleep, Option<&LastHurt>)>,
    players: &mut QueryState<&sleep::Sleeping>,
    mut lying: Local<Vec<(Entity, Asleep, bool)>>,
) {
    lying.extend(
        sleepers.iter(world).map(|(mob, asleep, hurt)| {
            (mob, *asleep, hurt.is_some_and(|h| h.tick >= asleep.since))
        }),
    );
    if lying.is_empty() {
        return;
    }
    let taken: Vec<IVec3> = players.iter(world).map(|sleeping| sleeping.head).collect();
    for (mob, asleep, hurt) in lying.drain(..) {
        let disturbed = hurt
            || world.get::<Dead>(mob).is_some()
            || !sleep::bed_is_taken(world, asleep.head)
            || taken.contains(&asleep.head);
        if disturbed {
            get_up(world, mob);
        } else {
            hold(world, mob, asleep.head);
        }
    }
}
