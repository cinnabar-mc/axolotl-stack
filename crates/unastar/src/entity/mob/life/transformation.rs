//! Running `minecraft:transformation` (the component is
//! `mob::components::transformation`).

use bevy_ecs::prelude::*;
use glam::DVec3;
use tracing::warn;

use crate::ecs::resources::TickCounter;
use crate::entity::components::{Position, Rotation, Tags};
use crate::entity::mob::components::{TransformationConfig, TransformationDue};
use crate::entity::mob::gear::MobEquipment;
use crate::entity::mob::gear::inventory::drop_inventory;
use crate::entity::mob::interaction::naming::set_custom_name;
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::entity::mob::state::{Dead, Persistent};
use crate::entity::mob::{MobKind, spawn_transformed};
use crate::entity::riding::{self, Leave};

/// A mob due to transform: itself, its transformation, feet and facing.
type Due = (Entity, TransformationConfig, DVec3, f32);

/// Living mobs that carry a transformation that runs.
type Transforming<'a> = (
    Entity,
    &'a TransformationConfig,
    Option<&'a TransformationDue>,
    &'a Position,
    Option<&'a Rotation>,
);

/// System (exclusive, `EntityLogicSet`): every living mob with a
/// [`TransformationConfig`] becomes its target `delay_ticks` after it gained
/// it: the target spawns at its feet with its facing, through the target's
/// event or `minecraft:entity_transformed` (which sees the old mob, so a baby
/// can stay one), takes its equipment when the transformation preserves it
/// and what every mob keeps ([`carry_over`]), the old mob's inventory falls
/// when the transformation drops it, the transformation sound plays, and the
/// mob despawns. A mob that rides gets off first, and its own riders get off
/// beside the new mob, which takes neither them nor a saddle (provisional: no
/// transformation of a ridden mob is captured). A target that cannot be
/// spawned leaves the mob as it is (the transformation is dropped and logged).
pub fn tick_transformations(
    world: &mut World,
    mobs: &mut QueryState<Transforming<'static>, (With<MobKind>, Without<Dead>)>,
    mut started: Local<Vec<(Entity, u64)>>,
    mut due: Local<Vec<Due>>,
) {
    let now = world.resource::<TickCounter>().current;
    for (mob, config, at, position, rotation) in mobs.iter(world) {
        match at {
            None => started.push((mob, now + u64::from(config.delay_ticks))),
            Some(TransformationDue(tick)) if now >= *tick => due.push((
                mob,
                config.clone(),
                position.0,
                rotation.map_or(0.0, |rotation| rotation.yaw),
            )),
            Some(_) => {}
        }
    }
    for (mob, tick) in started.drain(..) {
        if tick <= now {
            let config = world.get::<TransformationConfig>(mob).cloned();
            let feet = world.get::<Position>(mob).map(|p| p.0);
            let yaw = world.get::<Rotation>(mob).map_or(0.0, |r| r.yaw);
            if let (Some(config), Some(feet)) = (config, feet) {
                due.push((mob, config, feet, yaw));
            }
        } else {
            world.entity_mut(mob).insert(TransformationDue(tick));
        }
    }
    for (mob, config, mut feet, yaw) in due.drain(..) {
        if riding::dismount(world, mob, Leave::Unseated) {
            // It changes where it got off its mount.
            feet = world.get::<Position>(mob).map_or(feet, |p| p.0);
        }
        match spawn_transformed(world, &config.into, feet, yaw, mob) {
            Ok(into) => {
                carry_over(world, mob, into);
                if config.preserve_equipment
                    && let Some(equipment) = world.get::<MobEquipment>(mob).cloned()
                {
                    world.entity_mut(into).insert(equipment);
                }
                if config.drop_inventory {
                    drop_inventory(world, mob, false);
                }
                if let Some(sound) = &config.sound
                    && let Some(centre) = body_centre(world, mob)
                {
                    play_level_sound(world, Some(into), centre, sound, -1);
                }
                // Its lead stays behind instead of vanishing with it.
                crate::entity::mob::leash::release(world, mob, None);
                riding::let_off(world, mob);
                world.despawn(mob);
            }
            Err(error) => {
                warn!(into = %config.into.identifier, %error, "transformation target cannot be spawned");
                world
                    .entity_mut(mob)
                    .remove::<(TransformationConfig, TransformationDue)>();
            }
        }
    }
}

/// What `mob` keeps when it becomes `into`, whatever its transformation asks:
/// its name, that it never despawns (a piglin wearing what a player dropped),
/// and its `/tag` tags. Provisional: no captured transformation is of a named,
/// a persistent or a tagged mob.
fn carry_over(world: &mut World, mob: Entity, into: Entity) {
    // It has what `mob` was given or wore.
    crate::entity::mob::persistence::mark_exchanged(world, into);
    if let Some(name) = crate::command::context::name_tag(world, mob) {
        set_custom_name(&mut world.entity_mut(into), &name);
    }
    if world.get::<Persistent>(mob).is_some() {
        world.entity_mut(into).insert(Persistent);
    }
    if let Some(tags) = world.get::<Tags>(mob).cloned() {
        world.entity_mut(into).insert(tags);
    }
}
