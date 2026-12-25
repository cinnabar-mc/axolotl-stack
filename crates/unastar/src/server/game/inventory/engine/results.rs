//! What a craft makes, and recipe-book crafts.
//!
//! A craft with one result puts it into the created-output slot at once. One
//! with more (a cake and its three buckets) leaves it to the request to create
//! them one after the other by index. Whatever a request does not put
//! somewhere would be lost with it, so such a request is refused.

use jolyne::valentine::{
    EnumsContainerEnumName as Name, ItemStackRequestCerealCraftRecipeAutoActionData as AutoCraft,
    ItemStackRequestCerealRecipeIngredientDataItemDescriptor as Descriptor,
    ItemStackRequestCerealSlotInfoData,
};

use super::{
    CREATED_OUTPUT_SLOT, GridCraftError, ItemStack, Request, ScreenKind, Status, Store,
    fresh_net_id,
};
use crate::crafting::automatic::Payment;
use crate::crafting::execution::{CraftOutput, CraftingExecutor, NamedIngredient};

/// The results of a request's craft it has not created yet, by index.
pub(super) type Results = Vec<Option<ItemStack>>;

/// A recipe-book craft: what is still to be paid, and what was.
pub(super) struct BookCraft<'a> {
    net_id: u32,
    payment: Payment<'a>,
    paid: Vec<ItemStack>,
}

/// The stacks a plan's results are.
pub(super) fn counted<'a>(
    outputs: impl Iterator<Item = CraftOutput<'a>>,
) -> Result<Vec<ItemStack>, Status> {
    outputs
        .map(|output| {
            let count = u8::try_from(output.count)
                .ok()
                .filter(|count| *count != 0)
                .ok_or_else(|| GridCraftError::UnrepresentableOutput.status())?;
            // Preserve the packet's aux, exact block state, NBT and registered
            // item handle.
            Ok(output.template.clone().with_count(count))
        })
        .collect()
}

impl Request<'_, '_> {
    /// Make `results`: a single one now, several when the request asks.
    pub(super) fn offer(&mut self, results: Vec<ItemStack>) -> Result<(), Status> {
        let mut results: Results = results
            .into_iter()
            .map(|result| Some(result.with_net_id(fresh_net_id())))
            .collect();
        match &mut results[..] {
            [] => return Err(Status::Emptycraftresults),
            [only] => {
                let only = only.take().expect("just offered");
                self.staging.set((Store::Ui, CREATED_OUTPUT_SLOT), only);
            }
            _ => {}
        }
        self.results = results;
        Ok(())
    }

    /// `Create`: put result `index` into the created-output slot, once, and
    /// only when nothing is left there.
    pub(super) fn create(&mut self, index: u8) -> Result<(), Status> {
        let output = (Store::Ui, CREATED_OUTPUT_SLOT);
        let result = self
            .results
            .get_mut(usize::from(index))
            .and_then(Option::take)
            .ok_or(Status::Invalidcraftresultindex)?;
        if !self.staging.get(self.stores, output).is_empty() {
            return Err(Status::Failedtosetcreateditemoutputslot);
        }
        self.staging.set(output, result);
        Ok(())
    }

    /// Whether a craft made something the request put nowhere.
    pub(super) fn results_left(&self) -> bool {
        self.results.iter().any(Option::is_some)
            || !self
                .staging
                .get(self.stores, (Store::Ui, CREATED_OUTPUT_SLOT))
                .is_empty()
    }

    /// `CraftRecipeAuto`: craft from the book. BDS 1.26.51 takes it only with
    /// the inventory or a crafting table open, and only when the ingredients
    /// it names are the recipe's.
    pub(super) fn craft_from_book(&mut self, craft: &AutoCraft) -> Result<(), Status> {
        if !matches!(
            self.ctx.screen,
            ScreenKind::Inventory | ScreenKind::Workbench
        ) {
            return Err(Status::Invalidcraftrequest);
        }
        let net_id = craft.recipe_net_id.raw_id;
        let crafting = self.ctx.crafting;
        let refused = |error| GridCraftError::Validation(error).status();
        let payment = crafting
            .payment(net_id, u32::from(craft.numberofrequestedcrafts))
            .map_err(refused)?;
        let large = crafting.requires_3x3(net_id).map_err(refused)?;
        if large && self.ctx.screen != ScreenKind::Workbench {
            return Err(Status::Mismatchedcraftingsize);
        }
        let named = craft.ingredients.iter().filter_map(|ingredient| {
            Some(match &ingredient.item_descriptor {
                Descriptor::EmptyItemDescriptorData(_) => return None,
                Descriptor::ItemNameDescriptorData(item) => NamedIngredient::Item {
                    name: &item.full_name,
                    aux: item.aux_value,
                },
                Descriptor::ItemTagDescriptorData(tag) => NamedIngredient::Tag(&tag.item_tag),
                Descriptor::MolangItemDescriptorData(molang) => {
                    NamedIngredient::Molang(&molang.tag_expression)
                }
            })
        });
        if !crafting.has_ingredients(net_id, named).map_err(refused)? {
            return Err(Status::Failedtomatchexpectedallowedanywhereconsumeditem);
        }
        // Refuse results nothing can hold before anything is paid.
        counted(payment.outputs())?;
        self.book = Some(BookCraft {
            net_id,
            payment,
            paid: Vec::new(),
        });
        Ok(())
    }

    /// `Consume` in a recipe-book craft: pay with `amount` of any stack in the
    /// main inventory or the grid. The results are made with the last payment.
    ///
    /// BDS 1.26.51 answers the hotbar's own container with
    /// `Consumeditemnotallowed` and the inventory's with `Cannotremoveitem`,
    /// although both hold the same stacks as the combined one it takes.
    ///
    /// All results of a request are one stack with one user data, so what
    /// passes its data on (a box to dye) pays only beside others with the very
    /// same: two boxes with different contents take two requests.
    pub(super) fn pay_recipe(
        &mut self,
        amount: u8,
        source: &ItemStackRequestCerealSlotInfoData,
    ) -> Result<(), Status> {
        match source.fullcontainername.container_name {
            Name::Combinedhotbarandinventorycontainer | Name::Craftinginputcontainer => {}
            Name::Inventorycontainer => return Err(Status::Cannotremoveitem),
            _ => return Err(Status::Consumeditemnotallowed),
        }
        let slot = self
            .resolve(source)
            .ok_or(Status::Consumeditemoutofallowedslotrange)?;
        let key = slot.key.ok_or(Status::Consumeditemoutofallowedslotrange)?;
        self.settle(&slot)?;
        let from = self.stack(&slot).clone();
        if from.is_empty() || !self.net_id_matches(source.net_id_variant, &slot) {
            return Err(Status::Mismatchslotexpectedconsumeditemnetidvariant);
        }
        if amount == 0 || amount > from.count {
            return Err(Status::Consumedtoomuchfromslot);
        }
        let crafting = self.ctx.crafting;
        let Some(book) = &mut self.book else {
            return Err(Status::Consumeditemnotallowed);
        };
        let net_id = book.net_id;
        if crafting.keeps_data_of(net_id, &from)
            && book
                .paid
                .iter()
                .any(|paid| crafting.keeps_data_of(net_id, paid) && paid.nbt() != from.nbt())
        {
            return Err(Status::Mismatchslotexpectedconsumeditem);
        }
        if !book.payment.pay(&from, amount) {
            return Err(Status::Failedtomatchexpectedallowedanywhereconsumeditem);
        }
        book.paid.push(from.clone());
        let results = if book.payment.is_complete() {
            let results = counted(book.payment.outputs())?;
            let paid = std::mem::take(&mut book.paid);
            Some(from_inputs(crafting, net_id, results, &paid))
        } else {
            None
        };
        self.touch(source, slot.key);
        let left = from.count - amount;
        self.staging.set(key, from.with_count(left));
        results.map_or(Ok(()), |results| self.offer(results))
    }

    /// Whether a recipe-book craft is paid for.
    pub(super) fn book_is_paid(&self) -> bool {
        self.book
            .as_ref()
            .is_none_or(|book| book.payment.is_complete())
    }
}

/// `results` of recipe `net_id` with the user data of the input it passes on:
/// a grid has one such cell, a recipe-book craft only equal ones
/// ([`Request::pay_recipe`]).
pub(super) fn from_inputs<'a>(
    crafting: &CraftingExecutor,
    net_id: u32,
    mut results: Vec<ItemStack>,
    inputs: impl IntoIterator<Item = &'a ItemStack>,
) -> Vec<ItemStack> {
    let kept = inputs
        .into_iter()
        .find(|input| crafting.keeps_data_of(net_id, input));
    if let (Some(input), Some(first)) = (kept, results.first_mut()) {
        *first = std::mem::take(first).with_raw_nbt(input.nbt().cloned());
    }
    results
}
