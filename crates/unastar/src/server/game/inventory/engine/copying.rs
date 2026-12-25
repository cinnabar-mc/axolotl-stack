//! Copying a book or a banner in the crafting grid
//! ([`crate::crafting::copying`]).

use super::{
    CREATED_OUTPUT_SLOT, ExpectedConsumption, GridCraftError, Request, ScreenKind, Status, Store,
    ValidationError, fresh_net_id,
};
use crate::crafting::copying::Copying;
use crate::crafting::execution::GridSize;

impl Request<'_, '_> {
    /// Create the copies the grid makes. The original stays in the grid: a
    /// request that consumes it is refused.
    pub(super) fn craft_copies(
        &mut self,
        copying: &Copying,
        num_crafts: u32,
    ) -> Result<(), Status> {
        let (size, cells) = if self.ctx.screen == ScreenKind::Workbench {
            (GridSize::ThreeByThree, 9)
        } else {
            (GridSize::TwoByTwo, 4)
        };
        let slots: Vec<u8> = (0..cells).filter_map(|cell| size.ui_slot(cell)).collect();
        let crafts = u8::try_from(num_crafts)
            .ok()
            .filter(|crafts| *crafts > 0)
            .ok_or(Status::Invalidnumcrafts)?;
        let grid: Vec<_> = slots
            .iter()
            .map(|slot| {
                self.staging
                    .get(self.stores, (Store::Ui, usize::from(*slot)))
            })
            .collect();
        let mismatch = GridCraftError::Validation(ValidationError::GridMismatch);
        let copies = copying
            .copies(&grid, crafts)
            .ok_or_else(|| mismatch.status())?;
        let mut used = copies.used.iter().map(|cell| ExpectedConsumption {
            ui_slot: slots[*cell],
            stack: grid[*cell].clone(),
            remaining: crafts,
            optional: false,
        });
        let consumption = std::array::from_fn(|_| used.next());
        self.consumption = consumption;
        self.staging.set(
            (Store::Ui, CREATED_OUTPUT_SLOT),
            copies.output.with_net_id(fresh_net_id()),
        );
        Ok(())
    }
}
