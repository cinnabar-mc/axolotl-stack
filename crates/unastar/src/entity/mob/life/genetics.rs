//! Genes (`minecraft:genetics`, compiled in `mob::components::genetics`):
//! each gene of a mob is a main and a hidden allele, whole numbers in the
//! gene's range. A mob that appears without parents draws both at random; a
//! bred one takes them from its parents, each replaced by a random one with
//! the mutation rate's chance. Every genetic variant whose allele conditions
//! hold then fires its birth event on the mob (the goat's
//! `minecraft:born_screamer` for main alleles 1 and 2 of 100).
//!
//! With `use_simplified_breeding` (the goat) main alleles come from the
//! parents' main alleles and hidden ones from their hidden ones, each from a
//! random parent; without it each parent passes on one of its two alleles at
//! random, and which parent gives the main one is random too.
//!
//! The alleles are saved (`super::wild_records`). A record without them, or
//! with ones that do not fit, still has what the genes gave the mob, because
//! that is component groups; as a parent it is given alleles again, drawn
//! among those that fire the birth event whose groups it wears, so a
//! screaming goat still has screaming kids.

use bevy_ecs::prelude::*;
use rand::Rng;

use crate::entity::EntityRandom;
use crate::entity::definition::{DefinitionState, apply_pending_definitions};
use crate::entity::mob::components::GeneticsConfig;
use crate::entity::mob::components::genetics::{AlleleRange, Gene, GeneticVariant};
use crate::entity::mob::events::fire_named;
use crate::entity::mob::{MobKind, derive_entity};

/// The two alleles of one gene.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Alleles {
    pub main: i32,
    pub hidden: i32,
}

/// A mob's alleles, one pair per gene of its `minecraft:genetics`.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct Genes(pub Box<[Alleles]>);

impl AlleleRange {
    fn draw(self, rng: &mut impl Rng) -> i32 {
        rng.gen_range(self.min..=self.max)
    }
}

/// Give `mob` random genes and fire their birth events. A mob without
/// `minecraft:genetics` is left alone (and draws nothing).
pub fn draw_genes(world: &mut World, mob: Entity) {
    let Some(config) = world.get::<GeneticsConfig>(mob).cloned() else {
        return;
    };
    let genes = {
        let rng = &mut world.resource_mut::<EntityRandom>().0;
        config
            .genes
            .iter()
            .map(|gene| Alleles {
                main: gene.alleles.draw(rng),
                hidden: gene.alleles.draw(rng),
            })
            .collect()
    };
    express(world, mob, &config, Genes(genes));
}

/// Give `baby` genes crossed from its parents' and fire their birth events.
pub fn inherit(world: &mut World, parents: [Entity; 2], baby: Entity) {
    let Some(config) = world.get::<GeneticsConfig>(baby).cloned() else {
        return;
    };
    let [Some(a), Some(b)] = parents.map(|parent| genes_of(world, parent)) else {
        draw_genes(world, baby);
        return;
    };
    if a.0.len() != config.genes.len() || b.0.len() != config.genes.len() {
        // Parents of another kind with other genes: nothing to cross.
        draw_genes(world, baby);
        return;
    }
    let genes = {
        let rng = &mut world.resource_mut::<EntityRandom>().0;
        config
            .genes
            .iter()
            .zip(a.0.iter().zip(b.0.iter()))
            .map(|(gene, (&a, &b))| cross(gene, a, b, rng))
            .collect()
    };
    express(world, baby, &config, Genes(genes));
}

/// One gene of a baby of parents with alleles `a` and `b`.
pub fn cross(gene: &Gene, a: Alleles, b: Alleles, rng: &mut impl Rng) -> Alleles {
    let mut pick = |x, y| if rng.gen_bool(0.5) { x } else { y };
    let bred = if gene.simplified_breeding {
        Alleles {
            main: pick(a.main, b.main),
            hidden: pick(a.hidden, b.hidden),
        }
    } else {
        let from_a = pick(a.main, a.hidden);
        let from_b = pick(b.main, b.hidden);
        let main = pick(from_a, from_b);
        Alleles {
            main,
            hidden: if main == from_a { from_b } else { from_a },
        }
    };
    let mut mutate = |allele| {
        if rng.gen_bool(gene.mutation_rate) {
            gene.alleles.draw(rng)
        } else {
            allele
        }
    };
    Alleles {
        main: mutate(bred.main),
        hidden: mutate(bred.hidden),
    }
}

/// Store `genes` and fire the birth event of every variant they match.
fn express(world: &mut World, mob: Entity, config: &GeneticsConfig, genes: Genes) {
    let events: Vec<_> = config
        .genes
        .iter()
        .zip(genes.0.iter())
        .flat_map(|(gene, &alleles)| {
            gene.variants
                .iter()
                .filter(move |variant| variant.matches(alleles))
                .map(|variant| variant.event.clone())
        })
        .collect();
    world.entity_mut(mob).insert(genes);
    for event in events {
        fire_named(world, mob, &event, None, "genetics");
    }
    apply_pending_definitions(world);
    derive_entity(world, mob);
}

/// `mob`'s genes; those of a mob restored without them are drawn to fit the
/// variant it shows (see the module docs) and kept.
fn genes_of(world: &mut World, mob: Entity) -> Option<Genes> {
    if let Some(genes) = world.get::<Genes>(mob) {
        return Some(genes.clone());
    }
    let config = world.get::<GeneticsConfig>(mob)?.clone();
    let shown: Vec<AlleleRange> = config
        .genes
        .iter()
        .map(|gene| {
            gene.variants
                .iter()
                .filter(|variant| wears(world, mob, variant))
                .find_map(|variant| variant.main.or(variant.both))
                .unwrap_or(gene.alleles)
        })
        .collect();
    let rng = &mut world.resource_mut::<EntityRandom>().0;
    let genes = Genes(
        config
            .genes
            .iter()
            .zip(shown)
            .map(|(gene, main)| Alleles {
                main: main.draw(rng),
                hidden: gene.alleles.draw(rng),
            })
            .collect(),
    );
    world.entity_mut(mob).insert(genes.clone());
    Some(genes)
}

/// Whether `mob` has every component group `variant`'s birth event adds.
fn wears(world: &World, mob: Entity, variant: &GeneticVariant) -> bool {
    let (Some(kind), Some(state)) = (world.get::<MobKind>(mob), world.get::<DefinitionState>(mob))
    else {
        return false;
    };
    kind.0
        .source
        .events
        .get(&*variant.event.0)
        .and_then(|event| event.add.as_ref())
        .is_some_and(|groups| {
            groups.iter().all(|group| {
                state
                    .group_history()
                    .any(|(name, added)| added && name == group)
            })
        })
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    use super::*;

    fn gene(simplified_breeding: bool, mutation_rate: f64) -> Gene {
        Gene {
            alleles: AlleleRange { min: 1, max: 100 },
            variants: [].into(),
            mutation_rate,
            simplified_breeding,
        }
    }

    #[test]
    fn simplified_breeding_never_shows_a_hidden_allele() {
        let mut rng = StdRng::seed_from_u64(3);
        let (a, b) = (
            Alleles {
                main: 1,
                hidden: 10,
            },
            Alleles {
                main: 2,
                hidden: 20,
            },
        );
        let mut mains = std::collections::BTreeSet::new();
        for _ in 0..200 {
            let kid = cross(&gene(true, 0.0), a, b, &mut rng);
            mains.insert(kid.main);
            assert!([10, 20].contains(&kid.hidden), "{kid:?}");
        }
        assert_eq!(Vec::from_iter(mains), [1, 2]);
        // Crossed genes take one allele of each parent, in either place.
        let mut mains = std::collections::BTreeSet::new();
        for _ in 0..200 {
            let kid = cross(&gene(false, 0.0), a, b, &mut rng);
            mains.insert(kid.main);
            let from_a = [1, 10].contains(&kid.main);
            assert_eq!(from_a, [2, 20].contains(&kid.hidden), "{kid:?}");
        }
        assert_eq!(Vec::from_iter(mains), [1, 2, 10, 20]);
    }

    #[test]
    fn a_mutated_allele_is_any_of_the_range() {
        let mut rng = StdRng::seed_from_u64(4);
        let same = Alleles { main: 1, hidden: 1 };
        let kids: std::collections::BTreeSet<i32> = (0..500)
            .map(|_| cross(&gene(true, 1.0), same, same, &mut rng).main)
            .collect();
        assert!(kids.len() > 80, "{} of 100 alleles", kids.len());
        assert!(kids.iter().all(|allele| (1..=100).contains(allele)));
    }
}
