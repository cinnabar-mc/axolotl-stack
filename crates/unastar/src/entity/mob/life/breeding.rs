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

use std::collections::BTreeMap;
use std::sync::Arc;

use bevy_ecs::message::{MessageCursor, Messages};
use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_data_i_ds as ids;
use rand::Rng;
use serde_json::Value;
use tracing::warn;
use unastar_data::actor_components::ActorComponent;
use unastar_data::actor_definitions::ActorDefinition;

use crate::ecs::resources::TickCounter;
use crate::entity::EntityRandom;
use crate::entity::components::{Player, Position};
use crate::entity::definition::DefinitionState;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::properties::ActorProperties;
use crate::entity::mob::components::caravan::strength_of;
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{BreedableConfig, ExperienceRewardConfig, OffspringConfig};
use crate::entity::mob::interaction::fire_self_event;
use crate::entity::mob::interaction::interact::set_love_flag;
use crate::entity::mob::life::{genetics, pets, trust};
use crate::entity::mob::state::{BreedCooldown, Dead, InLove, MateRequest};
use crate::entity::mob::{Inherited, MobKind, MobRegistry, constants, spawn_offspring};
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
    if !accepts(config_a, id_b)
        || !accepts(config_b, id_a)
        // Asked when they meet, not when they are fed: on BDS 1.26.71 pandas
        // fall in love without bamboo around them, and then have no cub.
        || !surroundings_suit(world, a, config_a)
        || !surroundings_suit(world, b, config_b)
    {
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

/// The kind of baby the spawn egg used on `parent` makes: what the parent's
/// definition pairs it with its own kind for (a frog's baby is a tadpole),
/// else its own kind. Provisional: no capture uses the egg of a mob whose
/// baby is of another kind.
pub(crate) fn egg_baby(world: &World, parent: Entity) -> Option<Arc<str>> {
    let own = &world.get::<MobKind>(parent)?.0.identifier;
    let paired = world
        .get::<OffspringConfig>(parent)
        .and_then(|config| config.pairs.iter().find(|(mate, _)| mate == own));
    Some(Arc::clone(paired.map_or(own, |(_, baby)| baby)))
}

/// The coat of a baby from the spawn egg used on `parent`, when the parent's
/// definition says how often a coat mutates: without one an axolotl's baby
/// would be the rare blue. So does a llama's, whose cria is born with neither
/// coat nor strength. Provisional: Java Edition breeds the mob with itself.
pub(crate) fn egg_coat(world: &mut World, parent: Entity) -> Option<Arc<str>> {
    let config = world.get::<OffspringConfig>(parent)?.clone();
    if config.variant_mutation <= 0.0 && strength_of(world, parent) <= 0 {
        return None;
    }
    let kind = Arc::clone(&world.get::<MobKind>(parent)?.0.identifier);
    let component = ActorComponent::Variant;
    inherited_look(world, [parent, parent], &kind, component, Some(&config))
}

/// The strength of a baby from the spawn egg used on `parent`, as [`egg_coat`].
pub(crate) fn egg_strength(world: &mut World, parent: Entity) -> Option<Arc<str>> {
    let kind = Arc::clone(&world.get::<MobKind>(parent)?.0.identifier);
    inherited_strength(world, [parent, parent], &kind)
}

/// Two parents have their babies at `position`; `false` when one could not be
/// spawned.
fn bear(world: &mut World, [a, b]: [Entity; 2], baby_id: &str, position: DVec3) -> bool {
    let offspring = world.get::<OffspringConfig>(a).cloned();
    let properties = offspring
        .as_ref()
        .map(|config| std::sync::Arc::clone(&config.property_inheritance))
        .unwrap_or_default();
    let extra_baby_chance = world
        .get::<BreedableConfig>(a)
        .map_or(0.0, |config| config.extra_baby_chance);
    let owner = pets::owner_for_baby(world, a, b);
    let feeders = trust::feeders(world, [a, b]);
    // Who fed the mob that asked, or else its mate.
    let breeder = [a, b]
        .into_iter()
        .find_map(|parent| world.get::<InLove>(parent)?.player)
        .filter(|player| world.get::<Player>(*player).is_some());
    let extra = world.resource_mut::<EntityRandom>().0.r#gen::<f32>() < extra_baby_chance;
    for _ in 0..1 + usize::from(extra) {
        let [coat, marks] = [ActorComponent::Variant, ActorComponent::MarkVariant]
            .map(|component| inherited_look(world, [a, b], baby_id, component, offspring.as_ref()));
        let strength = inherited_strength(world, [a, b], baby_id);
        let inherited = Inherited {
            groups: [coat.as_deref(), marks.as_deref(), strength.as_deref()],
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
        crate::entity::mob::mounts::stats::inherit(world, [a, b], baby);
        if let Some(player) = breeder {
            use jolyne::valentine::types::EnumsMinecraftEventingInteractionType as Interaction;
            crate::entity::mob::interaction::leash::interaction_event(
                world,
                player,
                a,
                Interaction::Breeding,
            );
            crate::server::game::telemetry::born(world, player, baby);
        }
        trust::born_to(world, baby, &feeders);
        crate::entity::mob::mounts::stats::inherit(world, [a, b], baby);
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

/// The component group a baby takes its look (`component`: its
/// `minecraft:variant` or `minecraft:mark_variant`) from: the one a random
/// parent wears, unless the roll falls below the mutation chance. Marks are
/// only inherited where the definition authors that chance for them. A mutated
/// baby gets any group of the range `mutation_strategy` `random` gives, or
/// draws its own when it is born. The baby wears it before `entity_born`, as
/// that event asks whether the rabbit already has a variant.
fn inherited_look(
    world: &mut World,
    parents: [Entity; 2],
    baby_id: &str,
    component: ActorComponent,
    config: Option<&OffspringConfig>,
) -> Option<Arc<str>> {
    let (mutation, random) = match (config, component) {
        (config, ActorComponent::MarkVariant) => {
            let config = config?;
            let marks = config.random_variants.map(|[_, marks]| marks);
            (config.mark_mutation?, marks)
        }
        (None, _) => (0.0, None),
        (Some(config), _) => (
            config.variant_mutation,
            config.random_variants.map(|[coats, _]| coats),
        ),
    };
    if component == ActorComponent::Variant
        && let Some(other) = denied_look(world, parents, baby_id, config)
    {
        return Some(other);
    }
    let groups = parents.map(|parent| worn_look(world, parent, component));
    if groups.iter().all(Option::is_none) {
        return None;
    }
    let rng = &mut world.resource_mut::<EntityRandom>().0;
    let [a, b] = groups;
    let inherited = if rng.gen_bool(0.5) { a } else { b };
    if rng.r#gen::<f32>() >= mutation {
        return inherited;
    }
    let (first, last) = random.filter(|(first, last)| first < last)?;
    let value = rng.gen_range(first..last);
    let baby = world.resource::<MobRegistry>().get(baby_id)?;
    look_group(&baby.source, component, value)
}

/// The group of the variant the baby of two parents of one variant gets
/// instead of theirs, when `deny_parents_variant` says so this time. That it is
/// never theirs is provisional: Java Edition's mooshrooms, whose chance (1 in
/// 1024) is the authored one.
fn denied_look(
    world: &mut World,
    parents: [Entity; 2],
    baby_id: &str,
    config: Option<&OffspringConfig>,
) -> Option<Arc<str>> {
    let (chance, first, last) = config?.denied?;
    let [a, b] = parents.map(|parent| {
        world
            .get::<EntityMetadata>(parent)
            .and_then(|metadata| appearance_id(metadata, ids::VARIANT))
    });
    let theirs = a.filter(|_| a == b)?;
    // The variants there are, less theirs: `last` stands in for it.
    let last = last.min(first.saturating_add(MAX_VARIANTS)) - 1;
    if last < first {
        return None;
    }
    let rng = &mut world.resource_mut::<EntityRandom>().0;
    if rng.r#gen::<f32>() >= chance {
        return None;
    }
    let drawn = rng.gen_range(first..=last);
    let value = drawn + i32::from(drawn >= theirs);
    let baby = world.resource::<MobRegistry>().get(baby_id)?;
    look_group(&baby.source, ActorComponent::Variant, value)
}

/// More variants than any mob has.
const MAX_VARIANTS: i32 = 1 << 16;

/// The chance that a baby may be one stronger than its roll.
const STRONGER_THAN_PARENTS: f64 = 0.03;

/// The component group that gives a baby its `minecraft:strength`: a roll up to
/// the stronger parent's, and now and then one more. Java Edition's rule:
/// provisional.
fn inherited_strength(world: &mut World, parents: [Entity; 2], baby_id: &str) -> Option<Arc<str>> {
    let [a, b] = parents.map(|parent| strength_of(world, parent));
    let most = a.max(b);
    if most <= 0 {
        return None;
    }
    let mut random = world.resource_mut::<EntityRandom>();
    let extra = i32::from(random.0.gen_bool(STRONGER_THAN_PARENTS));
    let value = random.0.gen_range(1..=most) + extra;
    let baby = world.resource::<MobRegistry>().get(baby_id)?;
    let group = |value| look_group(&baby.source, ActorComponent::Strength, value);
    // Nothing is stronger than the strongest group.
    group(value).or_else(|| group(value - extra))
}

/// The component group of `mob` that gives the look it shows: one that gives
/// nothing else (`coat_black`), or for a coat also one the mob wears that
/// brings more (the fox's coat comes with what it hunts; that a cub gets both
/// is provisional). Marks only come alone: the bee's is on the group it dies
/// by.
fn worn_look(world: &World, mob: Entity, component: ActorComponent) -> Option<Arc<str>> {
    let key = match component {
        ActorComponent::MarkVariant => ids::MARK_VARIANT,
        _ => ids::VARIANT,
    };
    let shown = appearance_id(world.get::<EntityMetadata>(mob)?, key)?;
    let source = &world.get::<MobKind>(mob)?.0.source;
    let alone = look_group(source, component, shown);
    if alone.is_some() || key == ids::MARK_VARIANT {
        return alone;
    }
    let state = world.get::<DefinitionState>(mob)?;
    let mut worn = state.group_history().filter(|(_, added)| *added);
    worn.find(|(group, _)| {
        let body = source.component_groups.get(*group);
        body.is_some_and(|body| shows(body, component, shown))
    })
    .map(|(group, _)| Arc::from(group))
}

/// Whether the component group `body` sets `component` to `value`.
fn shows(body: &BTreeMap<String, Value>, component: ActorComponent, value: i32) -> bool {
    body.get(component.name())
        .and_then(|look| look.get("value")?.as_i64())
        == Some(i64::from(value))
}

/// The component group of `source` that sets `component` to `value` and
/// nothing else.
fn look_group(source: &ActorDefinition, component: ActorComponent, value: i32) -> Option<Arc<str>> {
    source
        .component_groups
        .iter()
        .find(|(_, body)| body.len() == 1 && shows(body, component, value))
        .map(|(group, _)| Arc::from(group.as_str()))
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
