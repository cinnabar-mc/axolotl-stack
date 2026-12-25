//! `minecraft:genetics`: the genes of a mob (the goat's screaming), run by
//! `mob::life::genetics`.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use thiserror::Error;
use unastar_data::actor_components::body::{self, EventTrigger, ValueOrRange};

use super::common::{SelfEvent, SelfEventError, insert, self_event};
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::entity::mob::life::genetics::Alleles;

/// Why a `minecraft:genetics` body cannot be compiled.
#[derive(Debug, Error)]
pub enum GeneticsError {
    #[error("gene {gene} allele_range {min}..{max} is empty")]
    EmptyRange { gene: String, min: i32, max: i32 },
    #[error(transparent)]
    Event(#[from] SelfEventError),
}

impl ComponentError for GeneticsError {}

/// An inclusive range of allele numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlleleRange {
    pub min: i32,
    pub max: i32,
}

impl AlleleRange {
    pub fn contains(self, allele: i32) -> bool {
        (self.min..=self.max).contains(&allele)
    }
}

/// One `genetic_variants` entry: `event` fires when every condition holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneticVariant {
    pub main: Option<AlleleRange>,
    pub hidden: Option<AlleleRange>,
    pub both: Option<AlleleRange>,
    pub either: Option<AlleleRange>,
    pub event: SelfEvent,
}

impl GeneticVariant {
    pub fn matches(&self, alleles: Alleles) -> bool {
        let Alleles { main, hidden } = alleles;
        self.main.is_none_or(|range| range.contains(main))
            && self.hidden.is_none_or(|range| range.contains(hidden))
            && self
                .both
                .is_none_or(|range| range.contains(main) && range.contains(hidden))
            && self
                .either
                .is_none_or(|range| range.contains(main) || range.contains(hidden))
    }
}

/// One gene.
#[derive(Debug, Clone, PartialEq)]
pub struct Gene {
    pub alleles: AlleleRange,
    pub variants: Arc<[GeneticVariant]>,
    /// Chance that a bred allele is a random one instead of a parent's.
    pub mutation_rate: f64,
    pub simplified_breeding: bool,
}

/// `minecraft:genetics`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct GeneticsConfig {
    pub genes: Arc<[Gene]>,
}

/// Register the genetics kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    insert(builder, |b: body::Genetics| {
        let genes = b
            .genes
            .into_iter()
            .map(|gene| compile_gene(gene, b.mutation_rate))
            .collect::<Result<Vec<_>, _>>()?;
        Ok::<_, GeneticsError>(GeneticsConfig {
            genes: genes.into(),
        })
    })
}

fn range(value: &ValueOrRange<i32>) -> AlleleRange {
    match value {
        ValueOrRange::Value(value) => AlleleRange {
            min: *value,
            max: *value,
        },
        ValueOrRange::Range(range) => AlleleRange {
            min: range.range_min,
            max: range.range_max,
        },
    }
}

/// A variant's allele condition; a negative number is the published way to
/// set none.
fn condition(value: Option<ValueOrRange<i32>>) -> Option<AlleleRange> {
    value
        .as_ref()
        .map(range)
        .filter(|range| range.max >= 0 && range.min <= range.max)
}

fn compile_gene(gene: body::Gene, component_rate: f32) -> Result<Gene, GeneticsError> {
    let alleles = range(&gene.allele_range);
    if alleles.min > alleles.max {
        return Err(GeneticsError::EmptyRange {
            gene: gene.name,
            min: alleles.min,
            max: alleles.max,
        });
    }
    let variants = gene
        .genetic_variants
        .into_iter()
        .map(|variant| {
            Ok(GeneticVariant {
                main: condition(variant.main_allele),
                hidden: condition(variant.hidden_allele),
                both: condition(variant.both_allele),
                either: condition(variant.either_allele),
                event: self_event(&EventTrigger::Trigger(variant.birth_event))?,
            })
        })
        .collect::<Result<Vec<_>, SelfEventError>>()?;
    let rate = if gene.mutation_rate >= 0.0 {
        gene.mutation_rate
    } else {
        component_rate
    };
    Ok(Gene {
        alleles,
        variants: variants.into(),
        mutation_rate: f64::from(rate.clamp(0.0, 1.0)),
        simplified_breeding: gene.use_simplified_breeding,
    })
}
