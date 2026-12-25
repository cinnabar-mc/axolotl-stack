//! Running `minecraft:transformation` (the component is
//! `mob::components::transformation`).

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use rand::Rng;
use tracing::warn;

use crate::ecs::resources::TickCounter;
use crate::entity::components::{Health, Position, Rotation, Tags};
use crate::entity::definition::apply_pending_definition;
use crate::entity::mob::components::transformation::Assist;
use crate::entity::mob::components::{TransformationConfig, TransformationDue};
use crate::entity::mob::gear::inventory::drop_inventory;
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::interaction::naming::set_custom_name;
use crate::entity::mob::net::sound::{body_centre, play_level_sound};
use crate::entity::mob::state::{Dead, Persistent};
use crate::entity::mob::{MobKind, spawn_transformed};
use crate::entity::riding::{self, Leave};
use crate::entity::systems::BlockSource;
use crate::entity::{EntityRandom, spawn_item_drop};

/// The health of a mob that is about to be something else.
const LAST_HEALTH: f32 = 1.0;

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
/// can stay one), takes its equipment when the transformation preserves it,
/// its trades when it keeps its level, and what every mob keeps
/// ([`carry_over`]), the old mob's inventory and equipment fall when the
/// transformation drops them, the transformation sound plays, and the
/// mob despawns. A mob that rides gets off first, and its own riders get off
/// beside the new mob, which takes neither them nor a saddle (provisional: no
/// transformation of a ridden mob is captured). A target that cannot be
/// spawned leaves the mob as it is (the transformation is dropped and logged).
pub fn tick_transformations(
    world: &mut World,
    mobs: &mut QueryState<Transforming<'static>, (With<MobKind>, Without<Dead>)>,
    mut started: Local<Vec<(Entity, u64)>>,
    mut due: Local<Vec<Due>>,
    mut hurried: Local<Vec<(Entity, Assist, DVec3)>>,
) {
    let now = world.resource::<TickCounter>().current;
    for (mob, config, at, position, rotation) in mobs.iter(world) {
        if let (Some(assist), Some(_)) = (&config.assist, at) {
            hurried.push((mob, assist.clone(), position.0));
        }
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
        let tick = tick + begin(world, mob);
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
    assist(world, now, &mut hurried);
    for (mob, config, mut feet, yaw) in due.drain(..) {
        if riding::dismount(world, mob, Leave::Unseated) {
            // It changes where it got off its mount.
            feet = world.get::<Position>(mob).map_or(feet, |p| p.0);
        }
        match spawn_transformed(world, &config.into, feet, yaw, mob) {
            Ok(into) => {
                carry_over(world, mob, into);
                if config.keep_level {
                    crate::entity::mob::trade::carry_over(world, mob, into);
                }
                if config.drop_equipment {
                    drop_everything_worn(world, mob, feet);
                }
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

/// `mob` starts to transform: its sound plays, and the ticks its delay takes
/// beyond the fixed ones are drawn.
fn begin(world: &mut World, mob: Entity) -> u64 {
    let Some(config) = world.get::<TransformationConfig>(mob).cloned() else {
        return 0;
    };
    if let Some(sound) = &config.begin_sound
        && let Some(centre) = body_centre(world, mob)
    {
        play_level_sound(world, Some(mob), centre, sound, -1);
    }
    let (least, most) = config.delay_spread;
    if most == 0 {
        return 0;
    }
    let rng = &mut world.resource_mut::<EntityRandom>().0;
    u64::from(rng.gen_range(least..=most))
}

/// Blocks around the mobs in `hurried` take ticks off their delays.
fn assist(world: &mut World, now: u64, hurried: &mut Vec<(Entity, Assist, DVec3)>) {
    for (mob, assist, feet) in hurried.drain(..) {
        if world.resource_mut::<EntityRandom>().0.r#gen::<f32>() >= assist.chance {
            continue;
        }
        let (centre, radius) = (feet.floor().as_ivec3(), assist.radius);
        let span = -radius..=radius;
        let found = span
            .clone()
            .flat_map(|x| span.clone().map(move |y| (x, y)))
            .flat_map(|(x, y)| span.clone().map(move |z| IVec3::new(x, y, z)))
            .filter(|&offset| {
                world.block_at(centre + offset).is_some_and(|state| {
                    let mut blocks = assist.blocks.iter();
                    blocks.any(|&(first, last)| (first..=last).contains(&state))
                })
            })
            .take(assist.most)
            .count();
        let rng = &mut world.resource_mut::<EntityRandom>().0;
        let saved = (0..found)
            .filter(|_| rng.r#gen::<f32>() < assist.block_chance)
            .count();
        if let Some(mut due) = world.get_mut::<TransformationDue>(mob) {
            due.0 = due.0.saturating_sub(saved as u64).max(now);
        }
    }
}

/// `drop_equipment`: everything the mob holds and wears falls at `feet`.
fn drop_everything_worn(world: &mut World, mob: Entity, feet: DVec3) {
    let Some(mut equipment) = world.entity_mut(mob).take::<MobEquipment>() else {
        return;
    };
    for slot in GearSlot::ALL {
        let stack = equipment.take(slot).stack;
        if !stack.is_empty() {
            spawn_item_drop(world, feet, stack, None);
        }
    }
}

/// Whether the blow that emptied `mob`'s health turns it into something else
/// instead (a zombie's into a zombie villager): its damage sensor gave it a
/// transformation without a delay. The mob stays until that runs, this tick or
/// the next, with a last bit of health.
pub fn rises(world: &mut World, mob: Entity) -> bool {
    apply_pending_definition(world, mob);
    let turns = world
        .get::<TransformationConfig>(mob)
        .is_some_and(|config| config.delay_ticks == 0 && config.delay_spread.1 == 0);
    if turns && let Some(mut health) = world.get_mut::<Health>(mob) {
        health.current = LAST_HEALTH;
    }
    turns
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
