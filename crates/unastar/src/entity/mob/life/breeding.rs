//! Mating and love-mode expiry.
//!
//! The breed goal raises a [`MateRequest`] when two partners in love touch;
//! [`tick_breeding`] re-checks the pair, spawns the offspring at the first
//! parent through the `entity_born` path, copies the inherited properties
//! from a random parent, passes on a coat, genes ([`genetics`]), a pet's owner
//! and mixed colours ([`pets`]), clears love mode on both, starts their
//! `breed_cooldown` and spawns the `experience_reward.on_bred` experience.
//! A mob whose `breedable` `causes_pregnancy` (the sniffer) has no baby then:
//! the event it names for its mate makes it carry, and what it lays is up to
//! that. A baby of a kind that trusts players (the fox) trusts who fed its
//! parents ([`trust`]).
//! Love mode ends [`constants::LOVE_TICKS`] after feeding. Both timers are
//! deadlines on `TickCounter::current`; only love expiry has a visible
//! effect (the hearts flag), so only `InLove` is removed when it runs out.

use bevy_ecs::message::{MessageCursor, Messages};
use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_data_i_ds as ids;
use rand::Rng;
use tracing::warn;
use unastar_data::actor_components::ActorComponent;

use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::Position;
use crate::entity::definition::DefinitionState;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::properties::ActorProperties;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{BreedableConfig, ExperienceRewardConfig, OffspringConfig};
use crate::entity::mob::interaction::fire_self_event;
use crate::entity::mob::interaction::interact::set_love_flag;
use crate::entity::mob::life::{genetics, pets, trust};
use crate::entity::mob::state::{BreedCooldown, Dead, InLove, MateRequest};
use crate::entity::mob::{Inherited, MobKind, constants, spawn_offspring};
use crate::entity::systems::BlockSource;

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
    let cooldowns = [config_a.breed_cooldown, config_b.breed_cooldown];
    let Some(position) = world.get::<Position>(a).map(|p| p.0) else {
        return;
    };

    // Read before the love ends: `config_a` borrows the world.
    let pregnancy = config_a.causes_pregnancy.then(|| {
        let events = &config_a.mate_events;
        let event = events.iter().find(|(mate, _)| mate.as_ref() == id_b);
        event.map(|(_, event)| event.clone())
    });
    if let Some(event) = pregnancy {
        // Provisional: the mob that asked carries, its mate does not.
        if let Some(event) = event {
            fire_self_event(world, a, &event, Some(b));
        }
    } else if !bear(world, [a, b], &baby_id, position) {
        return;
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

/// Two parents have their babies at `position`; `false` when one could not be
/// spawned.
fn bear(world: &mut World, [a, b]: [Entity; 2], baby_id: &str, position: DVec3) -> bool {
    let offspring = world.get::<OffspringConfig>(a);
    let properties = offspring
        .map(|config| std::sync::Arc::clone(&config.property_inheritance))
        .unwrap_or_default();
    let variant_mutation = offspring.map_or(0.0, |config| config.variant_mutation);
    let extra_baby_chance = world
        .get::<BreedableConfig>(a)
        .map_or(0.0, |config| config.extra_baby_chance);
    let owner = pets::owner_for_baby(world, a, b);
    let feeders = trust::feeders(world, [a, b]);
    let extra = world.resource_mut::<EntityRandom>().0.r#gen::<f32>() < extra_baby_chance;
    for _ in 0..1 + usize::from(extra) {
        let coat = inherited_variant(world, [a, b], variant_mutation);
        let inherited = Inherited {
            group: coat.as_deref(),
            owner,
        };
        let baby = match spawn_offspring(world, baby_id, position, inherited) {
            Ok(baby) => baby,
            Err(error) => {
                warn!(baby = %baby_id, %error, "offspring could not be spawned");
                return false;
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
        trust::born_to(world, baby, &feeders);
    }
    true
}

/// Whether the blocks around `mob` suit `config` (a panda wants eight of
/// bamboo within five blocks). Reads at most the box of the largest radius,
/// 33 blocks a side, and only until enough are found.
pub fn surroundings_suit(world: &World, mob: Entity, config: &BreedableConfig) -> bool {
    let Some(feet) = world.get::<Position>(mob).map(|p| p.0) else {
        return false;
    };
    let origin = feet.floor().as_ivec3();
    config.surroundings.iter().all(|needed| {
        let reach = -needed.radius..=needed.radius;
        let cells = reach.clone().flat_map(|y| {
            let reach = reach.clone();
            reach
                .clone()
                .flat_map(move |x| reach.clone().map(move |z| IVec3::new(x, y, z)))
        });
        let wanted = |state: u32| {
            let mut blocks = needed.blocks.iter();
            blocks.any(|&(first, last)| (first..=last).contains(&state))
        };
        let found = cells
            .filter(|&cell| world.block_at(origin + cell).is_some_and(wanted))
            .take(needed.count as usize)
            .count();
        found == needed.count as usize
    })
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

/// The component group of `mob` that gives the variant it shows: one that
/// gives nothing else (`coat_black`), or one it wears that gives more (the
/// fox's coat comes with what it hunts; that a cub gets both is provisional).
fn variant_group(world: &World, mob: Entity) -> Option<std::sync::Arc<str>> {
    let shown = appearance_id(world.get::<EntityMetadata>(mob)?, ids::VARIANT)?;
    let groups = &world.get::<MobKind>(mob)?.0.source.component_groups;
    let mut shows = groups.iter().filter(|(_, body)| {
        body.get(ActorComponent::Variant.name())
            .and_then(|variant| variant.get("value")?.as_i64())
            == Some(i64::from(shown))
    });
    let state = world.get::<DefinitionState>(mob)?;
    let worn = |name: &str| {
        state
            .group_history()
            .any(|(group, added)| added && group == name)
    };
    shows
        .clone()
        .find(|(_, body)| body.len() == 1)
        .or_else(|| shows.find(|(group, _)| worn(group)))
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
