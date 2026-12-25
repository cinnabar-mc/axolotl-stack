//! Station crafts in a request: the server works the result out from the
//! station's slots and expects the request to take exactly its inputs.
//!
//! Statuses are BDS 1.26.51's where a capture shows them (`Invalidcraftresult`
//! for inputs that make nothing, and those of a refused enchant); the others are
//! ours.

use super::super::containers::{
    ANVIL_INPUT_SLOT, ANVIL_MATERIAL_SLOT, BEACON_PAYMENT_SLOT, CARTOGRAPHY_ADDITIONAL_SLOT,
    CARTOGRAPHY_INPUT_SLOT, ENCHANTING_INPUT_SLOT, ENCHANTING_MATERIAL_SLOT,
    GRINDSTONE_ADDITIONAL_SLOT, GRINDSTONE_INPUT_SLOT, LOOM_BANNER_SLOT, LOOM_DYE_SLOT,
    LOOM_PATTERN_SLOT, SMITHING_INPUT_SLOT, SMITHING_MATERIAL_SLOT, SMITHING_TEMPLATE_SLOT,
    station_inputs,
};
use super::super::stations::enchanting::Offered;
use super::super::stations::{StationRules, StationUse, anvil, grindstone, loom, smithing};
use super::{
    CREATED_OUTPUT_SLOT, CraftingGrid, EMPTY, ExpectedConsumption, GridCraftError, ItemStack,
    Request, ScreenKind, Status, Store, ValidationError, fresh_net_id,
};
use crate::crafting::execution::{GridSize, SmithingPlan};
use crate::entity::components::StationKind;
use crate::item::enchant::with_custom_name;
use crate::item::enchanting::enchanted;
use crate::registry::ItemRegistry;
use crate::server::game::maps::Maps;
use crate::server::game::maps::items::NewMap;
use crate::server::game::power::beacon::Choice;

/// What station crafts depend on besides the slots.
#[derive(Clone, Copy)]
pub struct StationContext<'a> {
    pub items: &'a ItemRegistry,
    pub rules: &'a StationRules,
    /// The player's experience levels.
    pub levels: i32,
    /// The enchanting offers the player was last shown.
    pub offered: Option<&'a Offered>,
    /// The maps in use, for the cartography table.
    pub maps: Option<&'a Maps>,
    /// New maps the player may make.
    pub new_maps: u32,
    /// The level of the beacon the player has open, 0 for none.
    pub beacon_level: u8,
    /// The offers of the trader whose screen is open.
    pub offers: Option<&'a [crate::server::game::trading::OpenOffer]>,
}

/// Inputs that make nothing, and anvil work the player cannot pay for.
const MAKES_NOTHING: Status = Status::Invalidcraftresult;

impl Request<'_, '_> {
    pub(super) fn station(&self) -> Option<StationKind> {
        match self.ctx.screen {
            ScreenKind::Station(station) => Some(station.kind),
            _ => None,
        }
    }

    fn ui_stack(&self, slot: u8) -> &ItemStack {
        self.staging
            .get(self.stores, (Store::Ui, usize::from(slot)))
    }

    /// Create a station's `output` and expect the request to take `inputs`
    /// (UI slot and amount).
    fn make(&mut self, output: ItemStack, inputs: &[(u8, u8)], used: StationUse) {
        let mut expected =
            inputs
                .iter()
                .filter(|(_, amount)| *amount != 0)
                .map(|&(ui_slot, remaining)| ExpectedConsumption {
                    ui_slot,
                    stack: self.ui_stack(ui_slot).clone(),
                    remaining,
                });
        let consumption = std::array::from_fn(|_| expected.next());
        self.consumption = consumption;
        self.staging.set(
            (Store::Ui, CREATED_OUTPUT_SLOT),
            output.with_net_id(fresh_net_id()),
        );
        self.station_use = Some(used);
    }

    /// `CraftRecipe` on a station's screen; `None` when the screen is none that
    /// takes it.
    pub(super) fn craft_station_recipe(
        &mut self,
        net_id: u32,
        num_crafts: u32,
    ) -> Option<Result<(), Status>> {
        match self.station()? {
            StationKind::SmithingTable => Some(self.craft_smithing(net_id, num_crafts)),
            StationKind::EnchantingTable => Some(self.craft_enchant(net_id, num_crafts)),
            kind @ (StationKind::Stonecutter | StationKind::CartographyTable) => {
                Some(self.craft_tagged(kind, net_id, num_crafts))
            }
            StationKind::Anvil
            | StationKind::Grindstone
            | StationKind::Loom
            | StationKind::Beacon => Some(Err(Status::Invalidrequestcraftactiontype)),
        }
    }

    /// Anvil: work the material into the input and name it the request's
    /// string `name`.
    pub(super) fn craft_anvil(&mut self, name: i32) -> Result<(), Status> {
        let station = self.ctx.station;
        let name = usize::try_from(name)
            .ok()
            .and_then(|index| self.strings.get(index))
            .map(|name| &**name);
        let work = anvil::work(
            self.ui_stack(ANVIL_INPUT_SLOT),
            self.ui_stack(ANVIL_MATERIAL_SLOT),
            name,
            &station.rules.repairs,
        )
        .ok_or(MAKES_NOTHING)?;
        let too_expensive = unastar_data::stations::anvil().too_expensive;
        if !self.ctx.creative && (work.levels >= too_expensive || work.levels > station.levels) {
            return Err(MAKES_NOTHING);
        }
        self.make(
            work.output,
            &[
                (ANVIL_INPUT_SLOT, work.target_used),
                (ANVIL_MATERIAL_SLOT, work.material_used),
            ],
            StationUse::Anvil {
                levels: work.levels,
            },
        );
        Ok(())
    }

    /// Grindstone. The action's recipe field names the stack network ID of the
    /// first input (captured: every other value makes nothing).
    pub(super) fn craft_grindstone(&mut self, named: i32) -> Result<(), Status> {
        let station = self.ctx.station;
        let input = self.ui_stack(GRINDSTONE_INPUT_SLOT);
        let additional = self.ui_stack(GRINDSTONE_ADDITIONAL_SLOT);
        let first = if input.is_empty() { additional } else { input };
        if first.is_empty() || first.net_id != named {
            return Err(MAKES_NOTHING);
        }
        let ground = grindstone::grind(input, additional, station.items, &station.rules.repairs)
            .ok_or(MAKES_NOTHING)?;
        let inputs = [
            (GRINDSTONE_INPUT_SLOT, input.count),
            (GRINDSTONE_ADDITIONAL_SLOT, additional.count),
        ];
        self.make(
            ground.output,
            &inputs,
            StationUse::Grindstone {
                value: ground.value,
            },
        );
        Ok(())
    }

    /// Loom: `pattern` in the dye's colour on `num_crafts` banners. A pattern
    /// item is needed, not used up (captured).
    pub(super) fn craft_loom(&mut self, pattern: &str, num_crafts: u8) -> Result<(), Status> {
        let banner = self.ui_stack(LOOM_BANNER_SLOT);
        let dye = self.ui_stack(LOOM_DYE_SLOT);
        if num_crafts == 0 {
            return Err(Status::Invalidnumcrafts);
        }
        if banner.count < num_crafts || dye.count < num_crafts {
            return Err(MAKES_NOTHING);
        }
        let output = loom::weave(banner, dye, self.ui_stack(LOOM_PATTERN_SLOT), pattern)
            .ok_or(MAKES_NOTHING)?;
        self.make(
            output.with_count(num_crafts),
            &[(LOOM_BANNER_SLOT, num_crafts), (LOOM_DYE_SLOT, num_crafts)],
            StationUse::Crafted,
        );
        Ok(())
    }

    /// Beacon: choose the powers with the effect ids `primary` and `secondary`
    /// for the item in the payment slot, which the request then destroys, in
    /// creative too.
    pub(super) fn pay_beacon(&mut self, primary: i32, secondary: i32) -> Result<(), Status> {
        let choice = Choice::new(self.ctx.station.beacon_level, primary, secondary)?;
        let payment = self.ui_stack(BEACON_PAYMENT_SLOT).clone();
        if payment.is_empty() {
            return Err(Status::Missingmaterialitem);
        }
        self.consumption[0] = Some(ExpectedConsumption {
            ui_slot: BEACON_PAYMENT_SLOT,
            stack: payment,
            remaining: 1,
        });
        self.station_use = Some(StationUse::Beacon(choice));
        Ok(())
    }

    /// Smithing table: advertised recipe `net_id`, one of each input.
    fn craft_smithing(&mut self, net_id: u32, num_crafts: u32) -> Result<(), Status> {
        if num_crafts != 1 {
            return Err(Status::Invalidnumcrafts);
        }
        let trims = &self.ctx.station.rules.trims;
        let base = self.ui_stack(SMITHING_INPUT_SLOT);
        let material = self.ui_stack(SMITHING_MATERIAL_SLOT);
        let template = self.ui_stack(SMITHING_TEMPLATE_SLOT);
        let plan = self
            .ctx
            .crafting
            .smithing(net_id, template, base, material)
            .map_err(|error| GridCraftError::Validation(error).status())?;
        let output = match plan {
            SmithingPlan::Transform(result) => smithing::transformed(result, base),
            SmithingPlan::Trim => trims
                .trimmed(base, template, material)
                .ok_or(MAKES_NOTHING)?,
        };
        self.make(
            output,
            &[
                (SMITHING_INPUT_SLOT, 1),
                (SMITHING_MATERIAL_SLOT, 1),
                (SMITHING_TEMPLATE_SLOT, 1),
            ],
            StationUse::Smithing,
        );
        Ok(())
    }

    /// Enchanting table: offer `net_id` of those shown for the stack in the
    /// table. The player needs the levels the offer shows and lapis for its
    /// position, and pays the position in lapis and in levels, or the levels it
    /// has. A creative player needs neither, and its request may not name the
    /// lapis (BDS 1.26.51, `testdata/bds-enchanting-requests.json`).
    fn craft_enchant(&mut self, net_id: u32, num_crafts: u32) -> Result<(), Status> {
        let station = self.ctx.station;
        let input = self.ui_stack(ENCHANTING_INPUT_SLOT);
        let (position, offer) = station
            .offered
            .and_then(|offered| offered.find(net_id, input.net_id))
            .ok_or(Status::Failedtofindrecipebynetid)?;
        if num_crafts != 1 {
            return Err(Status::Invalidnumcrafts);
        }
        if offer.enchantments.is_empty() {
            return Err(Status::Failedtoenchant);
        }
        let price = position + 1;
        if !self.ctx.creative && station.levels < offer.cost {
            return Err(Status::Insufficientplayerleveltoenchant);
        }
        if !self.ctx.creative && self.ui_stack(ENCHANTING_MATERIAL_SLOT).count < price {
            return Err(Status::Missingmaterialitem);
        }
        let output = enchanted(
            &input.clone().with_count(1),
            &offer.enchantments,
            station.items,
        )
        .ok_or(Status::Failedtoenchant)?;
        let lapis = if self.ctx.creative { 0 } else { price };
        self.make(
            output,
            &[
                (ENCHANTING_INPUT_SLOT, 1),
                (ENCHANTING_MATERIAL_SLOT, lapis),
            ],
            StationUse::Enchant {
                levels: i32::from(price).min(station.levels),
            },
        );
        Ok(())
    }

    /// Cartography table: what the map and the material in it make, `num_crafts`
    /// times. Which of the map recipes the client names does not matter: the
    /// table's slots say which work it is.
    fn craft_map(&mut self, num_crafts: u32) -> Result<(), Status> {
        let station = self.ctx.station;
        let map = self.ui_stack(CARTOGRAPHY_INPUT_SLOT);
        let material = self.ui_stack(CARTOGRAPHY_ADDITIONAL_SLOT);
        let crafts = u8::try_from(num_crafts)
            .ok()
            .filter(|crafts| *crafts != 0)
            .ok_or(Status::Invalidnumcrafts)?;
        if map.count < crafts || material.count < crafts {
            return Err(MAKES_NOTHING);
        }
        let made = station
            .maps
            .and_then(|maps| station.rules.maps.worked(map, material, maps));
        let inputs = [
            (CARTOGRAPHY_INPUT_SLOT, crafts),
            (CARTOGRAPHY_ADDITIONAL_SLOT, crafts),
        ];
        self.make_map(made, crafts, &inputs)
    }

    /// The crafting grid: what the filled map in it and the other items make,
    /// `num_crafts` times.
    pub(super) fn craft_map_in_grid(&mut self, num_crafts: u32) -> Result<(), Status> {
        let station = self.ctx.station;
        let (size, cells) = match self.ctx.screen {
            ScreenKind::Workbench => (GridSize::ThreeByThree, 9),
            _ => (GridSize::TwoByTwo, 4),
        };
        let slots: Vec<u8> = (0..cells).filter_map(|cell| size.ui_slot(cell)).collect();
        let grid: Vec<&ItemStack> = slots.iter().map(|slot| self.ui_stack(*slot)).collect();
        let crafts = u8::try_from(num_crafts)
            .ok()
            .filter(|crafts| *crafts != 0)
            .ok_or(Status::Invalidnumcrafts)?;
        let filled = || {
            grid.iter()
                .zip(&slots)
                .filter(|(stack, _)| !stack.is_empty())
        };
        if filled().any(|(stack, _)| stack.count < crafts) {
            return Err(GridCraftError::Validation(ValidationError::GridMismatch).status());
        }
        let made = station
            .maps
            .and_then(|maps| station.rules.maps.worked_in_grid(&grid, maps));
        let inputs: Vec<(u8, u8)> = filled().map(|(_, slot)| (*slot, crafts)).collect();
        self.make_map(made, crafts, &inputs)
    }

    /// Create what `crafts` crafts on a map made, if it is something the player
    /// may make now.
    fn make_map(
        &mut self,
        made: Option<(ItemStack, Option<NewMap>)>,
        crafts: u8,
        inputs: &[(u8, u8)],
    ) -> Result<(), Status> {
        let (output, new) = made
            .filter(|(_, new)| new.is_none() || self.ctx.station.new_maps > 0)
            .ok_or(MAKES_NOTHING)?;
        let count = output
            .count
            .checked_mul(crafts)
            .filter(|count| *count <= output.max_stack_size())
            .ok_or(MAKES_NOTHING)?;
        self.make(output.with_count(count), inputs, StationUse::Map(new));
        Ok(())
    }

    /// Give what the station made the request's string `name`, if it has one.
    /// A name has the length the anvil allows.
    pub(super) fn name_output(&mut self, name: i32) -> Result<(), Status> {
        let name = usize::try_from(name)
            .ok()
            .and_then(|index| self.strings.get(index))
            .map(|name| &**name)
            .filter(|name| !name.is_empty());
        let Some(name) = name else {
            return Ok(());
        };
        if name.chars().count() > unastar_data::stations::anvil().max_name_length {
            return Err(MAKES_NOTHING);
        }
        let output = (Store::Ui, CREATED_OUTPUT_SLOT);
        let named = with_custom_name(self.staging.get(self.stores, output), Some(name));
        self.staging.set(output, named);
        Ok(())
    }

    /// Stonecutter and cartography table: a recipe advertised for `kind`,
    /// matched against its input slots.
    pub(super) fn craft_tagged(
        &mut self,
        kind: StationKind,
        net_id: u32,
        num_crafts: u32,
    ) -> Result<(), Status> {
        let executor = self.ctx.crafting;
        if kind == StationKind::CartographyTable && executor.is_map_recipe(net_id) {
            return self.craft_map(num_crafts);
        }
        match executor.station(net_id) {
            Ok(Some(station)) if station == kind => {}
            Ok(_) => return Err(Status::Mismatchedrecipeforinputgriditems),
            Err(ValidationError::UnknownRecipe(_)) => {
                return Err(Status::Failedtofindrecipebynetid);
            }
            Err(_) => return Err(MAKES_NOTHING),
        }
        let slots = station_inputs(kind);
        let grid = CraftingGrid::Inventory(std::array::from_fn(|index| {
            slots.get(index).map_or(&EMPTY, |slot| self.ui_stack(*slot))
        }));
        let plan = executor
            .validate(net_id, grid, num_crafts)
            .map_err(|error| GridCraftError::Validation(error).status())?;
        let mut outputs = plan.outputs();
        let output = outputs.next().ok_or(Status::Emptycraftresults)?;
        if outputs.next().is_some() {
            return Err(GridCraftError::MultipleOutputs.status());
        }
        let count = u8::try_from(output.count)
            .ok()
            .filter(|count| *count != 0)
            .ok_or_else(|| GridCraftError::UnrepresentableOutput.status())?;
        let output = output.template.clone().with_count(count);
        let inputs: Vec<(u8, u8)> = slots.into_iter().zip(plan.consumption).collect();
        self.make(output, &inputs, StationUse::Crafted);
        Ok(())
    }
}
