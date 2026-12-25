//! Item stack requests written the way a client writes them: from the slots the
//! server told it about, with the stack ids it was given, and with the request's
//! own id for a slot the request has changed already.
//!
//! A list of steps names slots as `CONTAINER:SLOT`, or as `CONTAINER:SLOT!ID` for
//! a made-up stack id, `first:ITEM` for the first main-inventory stack of an item
//! with as many as are wanted, and `free` for the first empty main-inventory slot.

use jolyne::valentine::{
    EnumsContainerEnumName as Name, ItemStackRequestCerealBeaconPaymentActionData,
    ItemStackRequestCerealConsumeActionData, ItemStackRequestCerealCraftRecipeActionData,
    ItemStackRequestCerealCraftRecipeAutoActionData,
    ItemStackRequestCerealCraftRecipeOptionalActionData,
    ItemStackRequestCerealCraftRepairAndDisenchantActionData,
    ItemStackRequestCerealDestroyActionData, ItemStackRequestCerealDropActionData,
    ItemStackRequestCerealPlaceActionData, ItemStackRequestCerealSlotInfoData,
    ItemStackRequestCerealSwapActionData,
    ItemStackRequestPacketDataRequestDataActionsItem as Action,
    TypedServerNetIdstructRecipeNetIdTag,
};
use zuri_nbt::{NBTTag, tag};

use super::{CONTAINERS, MAIN, Room, Slot, bundled, slot, take};
use crate::item::ItemStack;
use crate::server::game::inventory::stations::enchanting::PlayerEnchanting;
use crate::server::game::inventory::test_support::recipe_id;

/// A slot of the open screen under the stack id the client knows.
#[derive(Clone, Copy)]
struct Named {
    name: Name,
    /// The bundle it is in.
    bundle: Option<i32>,
    slot: u8,
    id: i32,
    /// Where [`Sheet::slots`] has it; nowhere for one that is not on the screen.
    at: Option<usize>,
}

impl Named {
    fn info(self) -> ItemStackRequestCerealSlotInfoData {
        bundled(self.bundle, slot(self.name, self.slot, self.id))
    }
}

/// The open screen as a client shows it while it writes one request.
struct Sheet {
    request: i32,
    /// With whether this request changed it.
    slots: Vec<(Slot, bool)>,
}

impl Sheet {
    fn new(room: &mut Room, seat: usize) -> Self {
        let slots = room.slots(seat).into_iter().map(|slot| (slot, false));
        Self {
            request: room.seats[seat].next_request,
            slots: slots.collect(),
        }
    }

    /// The stack ID of the `which`th bundle the screen shows, from 1.
    fn bundle(&self, which: usize) -> Option<i32> {
        let mut bundles: Vec<i32> = Vec::new();
        for id in self.slots.iter().filter_map(|(slot, _)| slot.bundle) {
            if !bundles.contains(&id) {
                bundles.push(id);
            }
        }
        bundles.get(which.checked_sub(1)?).copied()
    }

    /// The slot `word` names. For `first:`, one with at least `amount`.
    fn find(&self, word: &str, amount: u8) -> Option<Named> {
        let main = |wanted: &dyn Fn(&ItemStack) -> bool| {
            let mut slots = self.slots.iter();
            slots.position(|(slot, _)| slot.name == MAIN && wanted(&slot.stack))
        };
        let (word, made_up): (_, Option<i32>) = match word.split_once('!') {
            Some((word, id)) => (word, Some(id.parse().expect(id))),
            None => (word, None),
        };
        let at = if word == "free" {
            // What was made is not in the sheet, so a slot this request changed
            // may be full by now.
            let mut slots = self.slots.iter();
            let free = |(slot, changed): &(Slot, bool)| {
                slot.name == MAIN && slot.stack.is_empty() && !changed
            };
            Some(slots.position(free)?)
        } else if let Some(item) = word.strip_prefix("first:") {
            let has = |stack: &ItemStack| stack.item_id() == item && stack.count >= amount.max(1);
            Some(main(&has)?)
        } else {
            let (container, number) = word.split_once(':').expect(word);
            let number = number.parse().expect(word);
            let nowhere = |name, id| {
                Some(Named {
                    name,
                    bundle: None,
                    slot: number,
                    id: made_up.unwrap_or(id),
                    at: None,
                })
            };
            if container == "created" {
                return nowhere(Name::Createdoutputcontainer, self.request);
            }
            let (container, bundle) = match container.strip_prefix("bundle") {
                Some("") => ("bundle", self.bundle(1)),
                Some(which) => ("bundle", self.bundle(which.parse().expect(word))),
                None => (container, None),
            };
            let known = CONTAINERS.iter().find(|(known, _)| *known == container);
            let (_, name) = *known.expect(word);
            let mut slots = self.slots.iter();
            let at = slots.position(|(slot, _)| {
                slot.name == name && slot.slot == number && slot.bundle == bundle
            });
            if at.is_none() {
                return nowhere(name, 0);
            }
            at
        };
        let (slot, changed) = &self.slots[at?];
        let id = match changed {
            _ if slot.stack.is_empty() => 0,
            true => self.request,
            false => slot.stack.net_id,
        };
        Some(Named {
            name: slot.name,
            bundle: slot.bundle,
            slot: slot.slot,
            id: made_up.unwrap_or(id),
            at,
        })
    }

    fn stack(&self, named: Named) -> Option<&ItemStack> {
        named.at.map(|at| &self.slots[at].0.stack)
    }

    /// An amount: a number, or `all` there is in the slot `from` names.
    fn amount(&self, word: &str, from: &str) -> Option<u8> {
        if word != "all" {
            return Some(word.parse().expect(word));
        }
        let from = self.find(from, 1)?;
        Some(self.stack(from).map_or(1, |stack| stack.count))
    }

    /// `amount` leaves a slot.
    fn less(&mut self, from: Named, amount: u8) -> ItemStack {
        let Some(at) = from.at else {
            return ItemStack::empty();
        };
        let (slot, changed) = &mut self.slots[at];
        *changed = true;
        let stack = std::mem::take(&mut slot.stack);
        let gone = amount.min(stack.count);
        if gone < stack.count {
            slot.stack = stack.clone().with_count(stack.count - gone);
        }
        stack.with_count(gone)
    }

    fn put(&mut self, to: Named, moved: ItemStack) {
        let Some(at) = to.at else {
            return;
        };
        let (slot, changed) = &mut self.slots[at];
        *changed = true;
        if slot.stack.is_empty() {
            slot.stack = moved;
        } else {
            let count = slot.stack.count.saturating_add(moved.count);
            slot.stack = std::mem::take(&mut slot.stack).with_count(count);
        }
    }
}

/// A swap of two slots. It stays a function of its own: built in the middle of
/// [`Room::part`], optimised by the pinned compiler, the destination's
/// `dynamic_id` was left unwritten, and the packet announced a random length.
#[inline(never)]
fn swap(
    source: ItemStackRequestCerealSlotInfoData,
    destination: ItemStackRequestCerealSlotInfoData,
) -> Action {
    Action::SwapActionData(ItemStackRequestCerealSwapActionData {
        source,
        destination,
        ..Default::default()
    })
}

fn consume(amount: u8, source: Named) -> Action {
    Action::ConsumeActionData(ItemStackRequestCerealConsumeActionData {
        amount,
        source: source.info(),
        ..Default::default()
    })
}

fn craft(raw_id: u32, crafts: u8) -> Action {
    Action::CraftRecipeActionData(ItemStackRequestCerealCraftRecipeActionData {
        recipe_net_id: TypedServerNetIdstructRecipeNetIdTag { raw_id },
        numberofrequestedcrafts: crafts,
        ..Default::default()
    })
}

impl Room {
    /// Send the request a step describes, its parts divided by `;`. `None`, and
    /// nothing sent, if it names something the client does not have.
    pub(super) fn send_request(&mut self, seat: usize, text: &str) -> Option<()> {
        let mut sheet = Sheet::new(self, seat);
        let mut actions = Vec::new();
        let mut strings = Vec::new();
        for part in text.split(" ; ") {
            let words: Vec<&str> = part.split(' ').collect();
            if let ["rename", name] = words[..] {
                strings.push(name);
            }
            actions.push(self.part(seat, &mut sheet, &words)?);
        }
        self.request(seat, &strings, |_| actions);
        Some(())
    }

    fn part(&mut self, seat: usize, sheet: &mut Sheet, words: &[&str]) -> Option<Action> {
        Some(match *words {
            [how @ ("take" | "place"), amount, from, to] => {
                let amount = sheet.amount(amount, from)?;
                let source = sheet.find(from, amount)?;
                let destination = sheet.find(to, 0)?;
                let moved = sheet.less(source, amount);
                sheet.put(destination, moved);
                if how == "take" {
                    take(amount, source.info(), destination.info())
                } else {
                    Action::PlaceActionData(ItemStackRequestCerealPlaceActionData {
                        amount,
                        source: source.info(),
                        destination: destination.info(),
                        ..Default::default()
                    })
                }
            }
            ["swap", a, b] => {
                let [source, destination] = [sheet.find(a, 1)?, sheet.find(b, 0)?];
                let [from, to] = [source, destination].map(|slot| sheet.less(slot, u8::MAX));
                sheet.put(destination, from);
                sheet.put(source, to);
                swap(source.info(), destination.info())
            }
            ["drop", amount, from] => {
                let amount = sheet.amount(amount, from)?;
                let source = sheet.find(from, amount)?;
                sheet.less(source, amount);
                Action::DropActionData(ItemStackRequestCerealDropActionData {
                    amount,
                    source: source.info(),
                    ..Default::default()
                })
            }
            ["consume", amount, from] => {
                let amount = sheet.amount(amount, from)?;
                let source = sheet.find(from, amount)?;
                sheet.less(source, amount);
                consume(amount, source)
            }
            ["destroy", amount, from] => {
                let amount = sheet.amount(amount, from)?;
                let source = sheet.find(from, amount)?;
                sheet.less(source, amount);
                Action::DestroyActionData(ItemStackRequestCerealDestroyActionData {
                    amount,
                    source: source.info(),
                    ..Default::default()
                })
            }
            // The effect ids of the powers chosen at a beacon.
            ["beacon", primary, secondary] => {
                Action::BeaconPaymentActionData(ItemStackRequestCerealBeaconPaymentActionData {
                    primary_effect_id: primary.parse().expect(primary),
                    secondary_effect_id: secondary.parse().expect(secondary),
                    ..Default::default()
                })
            }
            ["craft", recipe, crafts] => craft(recipe_id(recipe), crafts.parse().expect(crafts)),
            // From the recipe book: what is consumed may lie anywhere.
            ["book", recipe, crafts] => {
                let raw_id = recipe_id(recipe);
                Action::CraftRecipeAutoActionData(ItemStackRequestCerealCraftRecipeAutoActionData {
                    recipe_net_id: TypedServerNetIdstructRecipeNetIdTag { raw_id },
                    numberofrequestedcrafts: crafts.parse().expect(crafts),
                    ..Default::default()
                })
            }
            ["grind", input] => {
                let input = sheet.find(input, 1)?;
                Action::CraftRepairAndDisenchantActionData(
                    ItemStackRequestCerealCraftRepairAndDisenchantActionData {
                        recipe_net_id: sheet.stack(input)?.net_id,
                        numberofrequestedcrafts: 1,
                        ..Default::default()
                    },
                )
            }
            // The name is among the request's strings.
            ["rename", _] => Action::CraftRecipeOptionalActionData(
                ItemStackRequestCerealCraftRecipeOptionalActionData::default(),
            ),
            ["offer", number] => {
                let number: u32 = number.parse().expect(number);
                let player = self.player(seat);
                let enchanting = self.world().get::<PlayerEnchanting>(player)?;
                craft(enchanting.offered()?.first_id + number, 1)
            }
            _ => panic!("no part of a request: {words:?}"),
        })
    }

    /// Take the offer at `index` of the open trader's list once and pay for it from
    /// the main inventory.
    pub(super) fn send_trade(&mut self, seat: usize, index: usize) -> Option<Offer> {
        let offer = self.seats[seat].offers.get(index)?.clone();
        let mut sheet = Sheet::new(self, seat);
        let mut actions = vec![craft(offer.id, 1)];
        for (item, count) in &offer.wants {
            let paid = sheet.find(&format!("first:{item}"), *count)?;
            sheet.less(paid, *count);
            actions.push(consume(*count, paid));
        }
        let made = sheet.find("created:50", 0)?;
        let free = sheet.find("free", 0)?;
        actions.push(take(offer.gives.1, made.info(), free.info()));
        self.request(seat, &[], |_| actions);
        Some(offer)
    }
}

/// What a trader sells: the items it wants for it and how many of each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Offer {
    pub id: u32,
    pub wants: Vec<(String, u8)>,
    pub gives: (String, u8),
}

/// The offers in the NBT of a trade screen; none a client could not read.
pub(super) fn offers(nbt: &[u8]) -> Vec<Offer> {
    let Ok(NBTTag::Compound(root)) =
        NBTTag::read(&mut &nbt[..], crate::world::block_entity::NetworkReader)
    else {
        return Vec::new();
    };
    let Some(NBTTag::List(recipes)) = root.0.get("Recipes") else {
        return Vec::new();
    };
    let item = |recipe: &tag::Compound, name: &str| {
        let Some(NBTTag::Compound(item)) = recipe.0.get(name) else {
            return None;
        };
        match (item.0.get("Name"), item.0.get("Count")) {
            (Some(NBTTag::String(name)), Some(NBTTag::Byte(count))) if count.0 != 0 => {
                Some((name.0.clone(), count.0))
            }
            _ => None,
        }
    };
    let offer = |recipe: &NBTTag| {
        let NBTTag::Compound(recipe) = recipe else {
            return None;
        };
        let Some(NBTTag::Int(id)) = recipe.0.get("netId") else {
            return None;
        };
        let wants = ["buyA", "buyB"].map(|name| item(recipe, name));
        Some(Offer {
            id: id.0 as u32,
            wants: wants.into_iter().flatten().collect(),
            gives: item(recipe, "sell")?,
        })
    };
    recipes.0.iter().filter_map(offer).collect()
}
