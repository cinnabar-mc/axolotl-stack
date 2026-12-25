//! What the wild animals add to a mob's saved record (`mob::persistence`):
//!
//! | Tag | Type | Meaning |
//! |---|---|---|
//! | `GoatHornCount` | Int | the horns a goat still has |
//! | `GeneArray` | List of Compound | one `MainAllele` and `HiddenAllele` (Int) per gene of `minecraft:genetics` |
//! | `Variant` | Int | the `minecraft:variant` a mob shows, also one no component group of it sets |
//! | `MarkVariant` | Int | the `minecraft:mark_variant` a mob shows, likewise |
//! | `CarrotsEaten` | Int | the bites a crop eater has had since it was last full |
//! | `MoreCarrotTicks` | Int | ticks until it looks for a crop again |
//! | `HomePos` | List of 3 Float | where the home of a mob with `minecraft:home` is |
//! | `HomeDimensionId` | Int | the dimension it is in: 0, the only one here |
//! | `TrustedPlayer…` | several | whom a fox trusts (`super::trust`) |
//! | `DugBlocks` | List of Int | x, y and z of each block a sniffer remembers digging in; a tag of ours |
//!
//! Names and types are those the public description of Bedrock's level format
//! gives BDS's records; no goat or rabbit record of BDS is committed to
//! compare with. The rest of what these animals do is in the shared tags: a
//! rolled up armadillo in `properties` and `definitions`, scutes in
//! `entries`. A ram's cooldown is not saved: it starts anew, as it does for a
//! new goat.

use std::collections::HashMap;

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::actor_data_i_ds as ids;
use unastar_data::actor_components::ActorComponent;
use zuri_nbt::{NBTTag, tag};

use super::genetics::{Alleles, Genes};
use crate::ecs::TickCounter;
use crate::entity::definition::DefinitionState;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::{Appetite, MobBrain};
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::components::{GeneticsConfig, Home, RaidGardenGoal};
use crate::entity::mob::persistence::ActorDecodeError;

const HORNS: &str = "GoatHornCount";
const GENES: &str = "GeneArray";
const MAIN: &str = "MainAllele";
const HIDDEN: &str = "HiddenAllele";
const VARIANT: &str = "Variant";
const MARK_VARIANT: &str = "MarkVariant";
const BITES: &str = "CarrotsEaten";
const HUNGRY_IN: &str = "MoreCarrotTicks";
const HOME: &str = "HomePos";
const HOME_DIMENSION: &str = "HomeDimensionId";
const DUG: &str = "DugBlocks";

fn now(world: &World) -> u64 {
    world
        .get_resource::<TickCounter>()
        .map_or(0, |tick| tick.current)
}

fn has(world: &World, mob: Entity, component: ActorComponent) -> bool {
    world
        .get::<DefinitionState>(mob)
        .is_some_and(|state| state.has_actor_component(component))
}

/// The tags of `mob`, none for a mob with nothing of the above.
pub fn save(world: &World, mob: Entity) -> Vec<(&'static str, NBTTag)> {
    let mut out = Vec::new();
    let int = |value: i32| NBTTag::Int(value.into());
    let metadata = world.get::<EntityMetadata>(mob);
    let shown = |key| appearance_id(metadata?, key);
    let horned = world
        .get::<MobKind>(mob)
        .is_some_and(|kind| kind.0.native.horns.is_some());
    if horned && let Some(horns) = shown(ids::GOAT_HORN_COUNT) {
        out.push((HORNS, int(horns)));
    }
    for (component, key, name) in [
        (ActorComponent::Variant, ids::VARIANT, VARIANT),
        (ActorComponent::MarkVariant, ids::MARK_VARIANT, MARK_VARIANT),
    ] {
        if has(world, mob, component)
            && let Some(variant) = shown(key)
        {
            out.push((name, int(variant)));
        }
    }
    if let Some(genes) = world.get::<Genes>(mob) {
        let pairs = genes.0.iter().map(|alleles| {
            NBTTag::Compound(
                tag::Compound::builder()
                    .with_int(MAIN, alleles.main)
                    .with_int(HIDDEN, alleles.hidden)
                    .build(),
            )
        });
        out.push((GENES, NBTTag::List(tag::List(pairs.collect()))));
    }
    if world.get::<RaidGardenGoal>(mob).is_some()
        && let Some(brain) = world.get::<MobBrain>(mob)
    {
        let appetite = brain.appetite(now(world));
        let saved = |value: u64| int(i32::try_from(value).unwrap_or(i32::MAX));
        out.push((BITES, saved(u64::from(appetite.bites))));
        out.push((HUNGRY_IN, saved(appetite.wait)));
    }
    if let Some(home) = world.get::<Home>(mob) {
        let axes = home.0.to_array();
        let axes = axes.map(|axis| NBTTag::Float(tag::Float(axis as f32)));
        out.push((HOME, NBTTag::List(tag::List(axes.to_vec()))));
        out.push((HOME_DIMENSION, int(0)));
    }
    if let Some(brain) = world.get::<MobBrain>(mob) {
        let dug: Vec<NBTTag> = brain
            .dug_blocks()
            .flat_map(|block| block.to_array().map(int))
            .collect();
        if !dug.is_empty() {
            out.push((DUG, NBTTag::List(tag::List(dug))));
        }
    }
    out.extend(super::trust::save(world, mob));
    out
}

/// Give a restored `mob` what `fields` says. Numbers outside what the mob's
/// definition allows are brought into it; alleles that do not fit its genes
/// are left out (`super::genetics` draws fitting ones when they are needed).
pub fn restore(
    world: &mut World,
    mob: Entity,
    fields: &HashMap<String, NBTTag>,
) -> Result<(), ActorDecodeError> {
    let horns = int(fields, HORNS)?;
    let variant = int(fields, VARIANT)?;
    let mark = int(fields, MARK_VARIANT)?;
    let genes = genes(fields)?;
    let bites = int(fields, BITES)?;
    let hungry_in = int(fields, HUNGRY_IN)?;
    let home = home(fields)?;
    if let Some(home) = home
        && world.get::<Home>(mob).is_some()
    {
        world.entity_mut(mob).insert(home);
    }

    let native_horns = world
        .get::<MobKind>(mob)
        .and_then(|kind| kind.0.native.horns);
    let variant = variant.filter(|_| has(world, mob, ActorComponent::Variant));
    let mark = mark.filter(|_| has(world, mob, ActorComponent::MarkVariant));
    if let Some(mut metadata) = world.get_mut::<EntityMetadata>(mob) {
        if let (Some(horns), Some(most)) = (horns, native_horns) {
            metadata.set_int(ids::GOAT_HORN_COUNT, horns.clamp(0, most));
        }
        if let Some(variant) = variant {
            metadata.set_int(ids::VARIANT, variant);
        }
        if let Some(mark) = mark {
            metadata.set_int(ids::MARK_VARIANT, mark);
        }
    }
    if let (Some(genes), Some(config)) = (genes, world.get::<GeneticsConfig>(mob)) {
        let fits = genes.len() == config.genes.len()
            && config.genes.iter().zip(&genes).all(|(gene, pair)| {
                gene.alleles.contains(pair.main) && gene.alleles.contains(pair.hidden)
            });
        if fits {
            world.entity_mut(mob).insert(Genes(genes.into()));
        }
    }
    let now = now(world);
    if let Some(goal) = world.get::<RaidGardenGoal>(mob) {
        let most = goal.max_to_eat.unwrap_or(u32::MAX);
        let appetite = Appetite {
            bites: u32::try_from(bites.unwrap_or(0)).unwrap_or(0).min(most),
            wait: u64::try_from(hungry_in.unwrap_or(0))
                .unwrap_or(0)
                .min(u64::from(goal.full_ticks)),
        };
        if let Some(mut brain) = world.get_mut::<MobBrain>(mob) {
            brain.set_appetite(appetite, now);
        }
    }
    let dug = dug_blocks(fields)?;
    if let Some(mut brain) = world.get_mut::<MobBrain>(mob) {
        brain.remember_dug(dug);
    }
    super::trust::restore(world, mob, fields)
}

fn dug_blocks(fields: &HashMap<String, NBTTag>) -> Result<Vec<IVec3>, ActorDecodeError> {
    let wrong = || ActorDecodeError::WrongType {
        name: DUG,
        kind: "a list of block positions",
    };
    let numbers = match fields.get(DUG) {
        None => return Ok(Vec::new()),
        Some(NBTTag::List(numbers)) => &numbers.0,
        Some(_) => return Err(wrong()),
    };
    let numbers = numbers
        .iter()
        .map(|number| match number {
            NBTTag::Int(number) => Ok(number.0),
            _ => Err(wrong()),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let (blocks, rest) = numbers.as_chunks::<3>();
    if !rest.is_empty() {
        return Err(wrong());
    }
    Ok(blocks.iter().copied().map(IVec3::from_array).collect())
}

fn int(
    fields: &HashMap<String, NBTTag>,
    name: &'static str,
) -> Result<Option<i32>, ActorDecodeError> {
    match fields.get(name) {
        None => Ok(None),
        Some(NBTTag::Int(value)) => Ok(Some(value.0)),
        Some(_) => Err(ActorDecodeError::WrongType {
            name,
            kind: "an Int",
        }),
    }
}

fn genes(fields: &HashMap<String, NBTTag>) -> Result<Option<Vec<Alleles>>, ActorDecodeError> {
    let wrong = || ActorDecodeError::WrongType {
        name: GENES,
        kind: "a list of allele pairs",
    };
    let pairs = match fields.get(GENES) {
        None => return Ok(None),
        Some(NBTTag::List(pairs)) => &pairs.0,
        Some(_) => return Err(wrong()),
    };
    pairs
        .iter()
        .map(|pair| {
            let NBTTag::Compound(pair) = pair else {
                return Err(wrong());
            };
            let (Some(NBTTag::Int(main)), Some(NBTTag::Int(hidden))) =
                (pair.0.get(MAIN), pair.0.get(HIDDEN))
            else {
                return Err(wrong());
            };
            Ok(Alleles {
                main: main.0,
                hidden: hidden.0,
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

fn home(fields: &HashMap<String, NBTTag>) -> Result<Option<Home>, ActorDecodeError> {
    let wrong = || ActorDecodeError::WrongFloatList { name: HOME, len: 3 };
    match fields.get(HOME) {
        None => Ok(None),
        Some(NBTTag::List(axes)) => match &axes.0[..] {
            [NBTTag::Float(x), NBTTag::Float(y), NBTTag::Float(z)] => {
                let home = DVec3::new(f64::from(x.0), f64::from(y.0), f64::from(z.0));
                home.is_finite()
                    .then_some(Some(Home(home)))
                    .ok_or_else(wrong)
            }
            _ => Err(wrong()),
        },
        Some(_) => Err(wrong()),
    }
}
