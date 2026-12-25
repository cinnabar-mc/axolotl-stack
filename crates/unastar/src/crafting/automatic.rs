//! Crafting from the recipe book: the recipe's ingredients are taken from
//! anywhere in the inventory instead of a laid out grid.
//!
//! The server knows the recipe and works the result out itself; the request
//! only says which stacks pay for it. Nothing is made before every ingredient
//! is paid for ([`Payment::is_complete`]).

use super::execution::{CraftOutput, Ingredient};
use crate::item::ItemStack;

/// What `num_crafts` crafts of a recipe take and make.
#[derive(Debug)]
pub struct Payment<'a> {
    /// Each different ingredient with how many it still needs, the one fewest
    /// items fit first, so that a stack pays for what nothing else can.
    needs: Vec<(&'a Ingredient, u32)>,
    templates: &'a [ItemStack],
    num_crafts: u32,
}

impl<'a> Payment<'a> {
    pub(super) fn new(
        ingredients: &'a [Ingredient],
        templates: &'a [ItemStack],
        num_crafts: u32,
    ) -> Self {
        let mut needs: Vec<(&Ingredient, u32)> = Vec::new();
        for ingredient in ingredients.iter().filter(|i| i.choices() > 0) {
            match needs.iter_mut().find(|(known, _)| *known == ingredient) {
                Some((_, needed)) => *needed += num_crafts,
                None => needs.push((ingredient, num_crafts)),
            }
        }
        needs.sort_by_key(|(ingredient, _)| ingredient.choices());
        Self {
            needs,
            templates,
            num_crafts,
        }
    }

    /// Count `amount` of `stack` towards the ingredients; `false`, and nothing
    /// counted, when they do not need that many of it.
    pub fn pay(&mut self, stack: &ItemStack, amount: u8) -> bool {
        let fitting = |(ingredient, _): &&mut (&Ingredient, u32)| ingredient.matches(stack);
        let needed: u32 = self
            .needs
            .iter_mut()
            .filter(fitting)
            .map(|(_, needed)| *needed)
            .sum();
        let mut left = u32::from(amount);
        if left == 0 || needed < left {
            return false;
        }
        for (_, needed) in self.needs.iter_mut().filter(fitting) {
            let paid = left.min(*needed);
            *needed -= paid;
            left -= paid;
        }
        true
    }

    pub fn is_complete(&self) -> bool {
        self.needs.iter().all(|(_, needed)| *needed == 0)
    }

    /// The results, once everything is paid for.
    pub fn outputs(&self) -> impl Iterator<Item = CraftOutput<'a>> + use<'a> {
        let num_crafts = self.num_crafts;
        self.templates
            .iter()
            .map(move |template| CraftOutput::of(template, num_crafts))
    }
}
