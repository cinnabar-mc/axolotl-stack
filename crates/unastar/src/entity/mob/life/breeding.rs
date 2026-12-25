//! Mating and love-mode expiry.
//!
//! The breed goal raises a [`MateRequest`] when two partners in love touch;
//! [`tick_breeding`] re-checks the pair, spawns the offspring at the first
//! parent through the `entity_born` path, copies the inherited properties
//! from a random parent, passes on a coat, genes ([`genetics`]), a pet's owner
//! and mixed colours ([`pets`]), clears love mode on both, starts their
//! `breed_cooldown` and spawns the `experience_reward.on_bred` experience.
//! Love mode ends [`constants::LOVE_TICKS`] after feeding. Both timers are
//! deadlines on `TickCounter::current`; only love expiry has a visible
//! effect (the hearts flag), so only `InLove` is removed when it runs out.

use bevy_ecs::message::{MessageCursor, Messages};
use bevy_ecs::prelude::*;
use jolyne::valentine::actor_data_i_ds as ids;
use rand::Rng;
use tracing::warn;
use unastar_data::actor_components::ActorComponent;

use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::Position;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::properties::ActorProperties;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{BreedableConfig, ExperienceRewardConfig, OffspringConfig};
use crate::entity::mob::interaction::interact::set_love_flag;
use crate::entity::mob::life::{genetics, pets};
use crate::entity::mob::state::{BreedCooldown, Dead, InLove, MateRequest};
use crate::entity::mob::{Inherited, MobKind, constants, spawn_offspring};

/// System (exclusive, `EntityLogicSet`): end expired love mode, then mate
/// the requested pairs. This is the only reader of [`MateRequest`] and
/// advances its message buffers once per tick.
pub fn tick_breeding(world: &mut World, mut cursor: Local<MessageCursor<MateRequest>>) {
    let now = world.resource::<TickCounter>().current;
    let expired: Vec<Entity> = world
        .query::<(Entity, &InLove)>()
        .iter(world)
        .filter(|(_, love)| love.until_tick <= now)
        .map(|(entity, _)| entity)
        .collect();
    for entity in expired {
        world.entity_mut(entity).remove::<InLove>();
        set_love_flag(world, entity, false);
    }
    let Some(messages) = world.get_resource::<Messages<MateRequest>>() else {
        return;
    };
    let requests: Vec<MateRequest> = cursor.read(messages).copied().collect();
    for request in requests {
        mate(world, request, now);
    }
    world.resource_mut::<Messages<MateRequest>>().update();
}

/// A living mob in love that can breed: its identifier and breed config.
fn lover(world: &World, entity: Entity, now: u64) -> Option<(&str, &BreedableConfig)> {
    if world.get::<Dead>(entity).is_some()
        || world
            .get::<InLove>(entity)
            .is_none_or(|love| love.until_tick <= now)
    {
        return None;
    }
    Some((
        world.get::<MobKind>(entity)?.0.identifier.as_ref(),
        world.get::<BreedableConfig>(entity)?,
    ))
}

fn mate(world: &mut World, MateRequest { a, b }: MateRequest, now: u64) {
    if a == b {
        return;
    }
    let (Some((id_a, config_a)), Some((id_b, config_b))) =
        (lover(world, a, now), lover(world, b, now))
    else {
        return;
    };
    let accepts = |config: &BreedableConfig, mate: &str| {
        config.breeds_with.iter().any(|kind| kind.as_ref() == mate)
    };
    if !accepts(config_a, id_b) || !accepts(config_b, id_a) {
        return;
    }
    let offspring = world.get::<OffspringConfig>(a);
    let baby_id = offspring
        .and_then(|config| config.pairs.iter().find(|(mate, _)| mate.as_ref() == id_b))
        .map_or(id_a, |(_, baby)| baby.as_ref())
        .to_owned();
    let properties = offspring
        .map(|config| std::sync::Arc::clone(&config.property_inheritance))
        .unwrap_or_default();
    let variant_mutation = offspring.map_or(0.0, |config| config.variant_mutation);
    let extra_baby_chance = config_a.extra_baby_chance;
    let pregnancy = config_a.pregnancy.as_ref().map(|events| {
        let event = events.iter().find(|(mate, _)| mate.as_ref() == id_b);
        event.map(|(_, event)| event.clone())
    });
    let cooldowns = [config_a.breed_cooldown, config_b.breed_cooldown];
    let Some(position) = world.get::<Position>(a).map(|p| p.0) else {
        return;
    };

    let owner = pets::owner_for_baby(world, a, b);
    // A pregnant mob has no baby now: its event does the rest (the turtle and
    // the frog lay eggs). One of the two parents, as in Java Edition.
    let babies = if let Some(event) = pregnancy {
        if let Some(event) = event {
            crate::entity::mob::events::fire_named(world, a, &event, Some(b), "breedable");
        }
        0
    } else {
        let extra = world.resource_mut::<EntityRandom>().0.r#gen::<f32>() < extra_baby_chance;
        1 + usize::from(extra)
    };
    for _ in 0..babies {
        let coat = inherited_variant(world, [a, b], variant_mutation);
        let inherited = Inherited {
            group: coat.as_deref(),
            owner,
        };
        let baby = match spawn_offspring(world, &baby_id, position, inherited) {
            Ok(baby) => baby,
            Err(error) => {
                warn!(baby = %baby_id, %error, "offspring could not be spawned");
                return;
            }
        };
        let parent = if world.resource_mut::<EntityRandom>().0.gen_bool(0.5) {
            a
        } else {
            b
        };
        inherit_properties(world, parent, baby, &properties);
        genetics::inherit(world, [a, b], baby);
        pets::inherit_colour(world, [a, b], baby);
    }
    for (parent, cooldown) in [a, b].into_iter().zip(cooldowns) {
        world
            .entity_mut(parent)
            .remove::<InLove>()
            .insert(BreedCooldown {
                until_tick: now + (cooldown.max(0.0) * constants::TICKS_PER_SECOND) as u64,
            });
        set_love_flag(world, parent, false);
    }
    let on_bred = world
        .get::<ExperienceRewardConfig>(a)
        .and_then(|reward| reward.on_bred.clone());
    if let Some(expr) = on_bred {
        let amount = crate::entity::mob::combat::death::experience_reward(world, a, &expr);
        crate::entity::xp_orb::spawn_experience(world, position, amount);
    }
}

/// The coat of a baby from the spawn egg used on `parent`, when the parent's
/// definition says how often a coat mutates: without one an axolotl's baby
/// would be the rare blue. Provisional: Java Edition breeds the mob with
/// itself.
pub(crate) fn egg_coat(world: &mut World, parent: Entity) -> Option<std::sync::Arc<str>> {
    let mutation = world.get::<OffspringConfig>(parent)?.variant_mutation;
    (mutation > 0.0)
        .then(|| inherited_variant(world, [parent, parent], mutation))
        .flatten()
}

/// The component group a baby takes its `minecraft:variant` from: the one a
/// random parent wears, unless the roll falls below `mutation` and the baby
/// draws its own when it is born. The baby wears it before `entity_born`, as
/// that event asks whether the rabbit already has a variant.
fn inherited_variant(
    world: &mut World,
    parents: [Entity; 2],
    mutation: f32,
) -> Option<std::sync::Arc<str>> {
    let groups = parents.map(|parent| variant_group(world, parent));
    if groups.iter().all(Option::is_none) {
        return None;
    }
    let rng = &mut world.resource_mut::<EntityRandom>().0;
    let [a, b] = groups;
    let inherited = if rng.gen_bool(0.5) { a } else { b };
    inherited.filter(|_| rng.r#gen::<f32>() >= mutation)
}

/// The component group of `mob` that gives nothing but the variant it shows
/// (`coat_black`).
fn variant_group(world: &World, mob: Entity) -> Option<std::sync::Arc<str>> {
    let shown = appearance_id(world.get::<EntityMetadata>(mob)?, ids::VARIANT)?;
    let groups = &world.get::<MobKind>(mob)?.0.source.component_groups;
    groups
        .iter()
        .find(|(_, body)| {
            body.len() == 1
                && body
                    .get(ActorComponent::Variant.name())
                    .and_then(|variant| variant.get("value")?.as_i64())
                    == Some(i64::from(shown))
        })
        .map(|(group, _)| std::sync::Arc::from(group.as_str()))
}

/// Copy the named properties from `parent` to `baby` (both must declare
/// them; the cow's offspring is its own kind).
fn inherit_properties(
    world: &mut World,
    parent: Entity,
    baby: Entity,
    names: &[std::sync::Arc<str>],
) {
    if names.is_empty() {
        return;
    }
    let Ok([parent, mut baby]) = world.get_entity_mut([parent, baby]) else {
        return;
    };
    let (Some(from), Some(mut to)) = (
        parent.get::<ActorProperties>(),
        baby.get_mut::<ActorProperties>(),
    ) else {
        return;
    };
    for (name, value) in from.named_values() {
        if names.iter().any(|wanted| wanted.as_ref() == name)
            && let Err(error) = to.set_named(name, value)
        {
            warn!(property = name, %error, "inherited property does not fit the offspring");
        }
    }
}
