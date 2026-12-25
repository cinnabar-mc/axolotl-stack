//! The multi recipes in the crafting grid ([`crate::crafting::special`]):
//! copying a book or a banner, fireworks, and repairing an item with another.

use super::{
    ExpectedConsumption, GridCraftError, Request, ScreenKind, Status, Store, ValidationError,
};
use crate::crafting::execution::GridSize;
use crate::crafting::special::Special;

impl Request<'_, '_> {
    /// Create what `special` makes of the grid and expect the request to take
    /// one item for each craft from every cell it uses. A copied original is
    /// none of them: it stays in the grid, and a request that takes it is
    /// refused.
    pub(super) fn craft_special(
        &mut self,
        special: &Special,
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
        let made = match special {
            Special::Copying(copying) => copying.copies(&grid, crafts),
            Special::Fireworks(fireworks) => fireworks.make(&grid, crafts),
            Special::Pottery(pottery) => pottery.make(&grid, crafts),
            Special::Repair => self.ctx.station.rules.repairs.in_grid(&grid, crafts),
        };
        let mismatch = GridCraftError::Validation(ValidationError::GridMismatch);
        let made = made.ok_or_else(|| mismatch.status())?;
        let mut used = made.used.iter().map(|cell| ExpectedConsumption {
            ui_slot: slots[*cell],
            stack: grid[*cell].clone(),
            remaining: crafts,
        });
        let consumption = std::array::from_fn(|_| used.next());
        self.consumption = consumption;
        self.offer(vec![made.output])
    }
}
