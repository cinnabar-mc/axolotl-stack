//! A trade in a request: the server knows the offer, its price and how often
//! it can still be used; the request says where the price is taken from.
//!
//! The price may come from the two trade slots or straight from the inventory
//! (`CraftRecipeAuto`, one trade at a time). What the trade gives cannot pay for
//! it. An offer without uses is answered as BDS 1.26.51 does; the other
//! refusals are ours. BDS sells offers of a tier the trader has not reached to
//! a client that asks for one, which no vanilla client does: ours only where the
//! protection lets it ([`Exploit::LockedOffers`](crate::protection::Exploit::LockedOffers)).

use super::super::stations::StationUse;
use super::{
    CREATED_OUTPUT_SLOT, ItemStackRequestCerealSlotInfoData, Request, ScreenKind, Status, Store,
    fresh_net_id,
};
use crate::entity::mob::trade::Cost;

/// What a trade still takes of one item.
pub(super) struct Owed {
    cost: Cost,
    count: u32,
}

impl Request<'_, '_> {
    pub(super) fn is_trading(&self) -> bool {
        matches!(self.ctx.screen, ScreenKind::Trade(_))
    }

    /// Use the offer numbered `net_id` `times` times.
    pub(super) fn craft_trade(&mut self, net_id: u32, times: u32) -> Result<(), Status> {
        let index = usize::try_from(net_id)
            .ok()
            .and_then(|id| id.checked_sub(1));
        let (index, offer) = index
            .and_then(|index| Some((index, self.ctx.station.offers?.get(index)?)))
            .ok_or(Status::Failedtofindrecipebynetid)?;
        if times == 0 {
            return Err(Status::Invalidnumcrafts);
        }
        if !offer.unlocked {
            return Err(Status::Actionrequestnotallowed);
        }
        if times > offer.uses_left.get() {
            return Err(Status::Invalidcraftresult);
        }
        let count = u32::from(offer.gives.count)
            .checked_mul(times)
            .and_then(|count| u8::try_from(count).ok())
            .filter(|&count| count > 0)
            .ok_or(Status::Invalidnumcrafts)?;
        self.owed = offer
            .costs
            .iter()
            .map(|(cost, each)| Owed {
                cost: cost.clone(),
                // Both are below 256: `times` made at most 255 items.
                count: u32::from(*each) * times,
            })
            .collect();
        let gives = offer.gives.clone().with_count(count);
        self.staging.set(
            (Store::Ui, CREATED_OUTPUT_SLOT),
            gives.with_net_id(fresh_net_id()),
        );
        self.station_use = Some(StationUse::Trade { index, times });
        Ok(())
    }

    /// `Consume` in a trade: `amount` of `source` goes to the trader.
    pub(super) fn pay(
        &mut self,
        amount: u8,
        source: &ItemStackRequestCerealSlotInfoData,
    ) -> Result<(), Status> {
        let slot = self
            .resolve(source)
            .ok_or(Status::Consumeditemoutofallowedslotrange)?;
        let Some(key) = slot.key.filter(|(store, index)| {
            *store == Store::Main || (*store == Store::Ui && *index != CREATED_OUTPUT_SLOT)
        }) else {
            return Err(Status::Consumeditemoutofallowedslotrange);
        };
        self.settle(&slot)?;
        let from = self.stack(&slot).clone();
        if amount == 0 || from.count < amount {
            return Err(Status::Consumedtoomuchfromslot);
        }
        if !self.net_id_matches(source.net_id_variant, &slot) {
            return Err(Status::Mismatchslotexpectedconsumeditemnetidvariant);
        }
        let mut left = u32::from(amount);
        for owed in &mut self.owed {
            if owed.cost.accepts(&from) {
                let paid = left.min(owed.count);
                owed.count -= paid;
                left -= paid;
            }
        }
        if left > 0 {
            // Another item, or more of it than the trade takes.
            return Err(Status::Mismatchslotexpectedconsumeditem);
        }
        let remaining = from.count - amount;
        self.touch(source, slot.key);
        self.staging.set(key, from.with_count(remaining));
        Ok(())
    }

    /// The trade was not paid in full.
    pub(super) fn owes(&self) -> bool {
        self.owed.iter().any(|owed| owed.count > 0)
    }
}
