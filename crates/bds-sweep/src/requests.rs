//! Item stack requests written as text (`request` orders), and the stacks the
//! client knows of, so that a slot can be named without its network id.
//!
//! ```text
//! request place 12 inventory:9 trade1:4 ; craft 3 1 ; consume 12 trade1:4 ; take 1 created:50@self hotbar:0 ;
//! ```
//!
//! Actions end with ` ;`, requests of one packet are separated by a `|` word.
//! A slot is `CONTAINER:SLOT`, for a bundle `dynamic#ID:SLOT`; `@N` gives its
//! network id, `@self` the id of its own request, `@prev` that of the request
//! before (what a client names a stack by whose id it has not been told yet).
//! Without one it is the id the server last gave the stack there, 0 for none.
//! `offer:N` in place of a recipe is the `N`th offer of the last trade screen,
//! counted from 0, `enchant:N` that of the last enchanting offers. `grind SLOT`
//! asks a grindstone for what the stack there becomes, `rename NAME` an anvil.

use std::collections::HashMap;

use crate::nbt::{self, Tag};
use anyhow::{Context, Result, bail, ensure};
use jolyne::valentine::{
    CerealizerNetworkItemStackDescriptorSerializedData as Stack, EnumsContainerEnumName as Name,
    EnumsItemStackRequestActionType as Kind, FullContainerName, InventoryContentPacket,
    InventorySlotPacket, ItemStackRequestCerealBeaconPaymentActionData,
    ItemStackRequestCerealConsumeActionData, ItemStackRequestCerealCraftCreativeActionData,
    ItemStackRequestCerealCraftRecipeActionData, ItemStackRequestCerealCraftRecipeAutoActionData,
    ItemStackRequestCerealCraftRecipeOptionalActionData,
    ItemStackRequestCerealCraftRepairAndDisenchantActionData,
    ItemStackRequestCerealCreateActionData, ItemStackRequestCerealDestroyActionData,
    ItemStackRequestCerealDropActionData, ItemStackRequestCerealPlaceActionData,
    ItemStackRequestCerealSlotInfoData as Slot, ItemStackRequestCerealSwapActionData,
    ItemStackRequestCerealTakeActionData,
    ItemStackRequestPacketDataRequestDataActionsItem as Action, ItemStackResponsePacket,
    TypedServerNetIdstructRecipeNetIdTag as Recipe,
};

/// The most requests and actions one order may hold.
const MAX_REQUESTS: usize = 64;
const MAX_ACTIONS: usize = 256;

/// The names orders use for containers.
const CONTAINERS: [(&str, Name); 38] = [
    ("hotbar", Name::Hotbarcontainer),
    ("inventory", Name::Inventorycontainer),
    ("combined", Name::Combinedhotbarandinventorycontainer),
    ("cursor", Name::Cursorcontainer),
    ("armor", Name::Armorcontainer),
    ("offhand", Name::Offhandcontainer),
    ("level", Name::Levelentitycontainer),
    ("barrel", Name::Barrelcontainer),
    ("shulker", Name::Shulkerboxcontainer),
    ("crafter", Name::Crafterlevelentitycontainer),
    ("horse", Name::Horseequipcontainer),
    ("dynamic", Name::Dynamiccontainer),
    ("grid", Name::Craftinginputcontainer),
    ("created", Name::Createdoutputcontainer),
    ("trade1", Name::Trade2Ingredient1Container),
    ("trade2", Name::Trade2Ingredient2Container),
    ("anvil", Name::Anvilinputcontainer),
    ("anvil-material", Name::Anvilmaterialcontainer),
    ("smithing", Name::Smithingtableinputcontainer),
    ("smithing-material", Name::Smithingtablematerialcontainer),
    ("smithing-template", Name::Smithingtabletemplatecontainer),
    ("grindstone", Name::Grindstoneinputcontainer),
    ("grindstone-more", Name::Grindstoneadditionalcontainer),
    ("enchanting", Name::Enchantinginputcontainer),
    ("lapis", Name::Enchantingmaterialcontainer),
    ("loom", Name::Loominputcontainer),
    ("loom-dye", Name::Loomdyecontainer),
    ("loom-pattern", Name::Loommaterialcontainer),
    ("cartography", Name::Cartographyinputcontainer),
    ("cartography-more", Name::Cartographyadditionalcontainer),
    ("stonecutter", Name::Stonecutterinputcontainer),
    ("furnace", Name::Furnaceingredientcontainer),
    ("furnace-fuel", Name::Furnacefuelcontainer),
    ("furnace-result", Name::Furnaceresultcontainer),
    ("brewing", Name::Brewingstandinputcontainer),
    ("brewing-result", Name::Brewingstandresultcontainer),
    ("brewing-fuel", Name::Brewingstandfuelcontainer),
    ("beacon", Name::Beaconpaymentcontainer),
];

/// Where a stack lies, however a packet calls its container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Place {
    /// The 36 slots of the main inventory.
    Main(u8),
    Armor(u8),
    Offhand,
    /// Cursor, crafting grid and the stations' slots.
    Ui(u8),
    /// The open block's, entity's or station's own slots.
    Open(u8),
    /// A bundle's.
    Dynamic(u32, u8),
}

/// The slot of `Ui` that holds what a craft made.
const CREATED: u8 = 50;
/// Window ids that are always there.
const WINDOW_INVENTORY: u32 = 0;
const WINDOW_OFFHAND: u32 = 119;
const WINDOW_ARMOR: u32 = 120;
const WINDOW_UI: u32 = 124;

fn place(container: &FullContainerName, slot: u8) -> Place {
    match container.container_name {
        Name::Hotbarcontainer
        | Name::Inventorycontainer
        | Name::Combinedhotbarandinventorycontainer => Place::Main(slot),
        Name::Armorcontainer => Place::Armor(slot),
        Name::Offhandcontainer => Place::Offhand,
        Name::Cursorcontainer => Place::Ui(0),
        Name::Createdoutputcontainer => Place::Ui(CREATED),
        Name::Dynamiccontainer => Place::Dynamic(container.dynamic_id.unwrap_or(0), slot),
        Name::Levelentitycontainer
        | Name::Barrelcontainer
        | Name::Shulkerboxcontainer
        | Name::Crafterlevelentitycontainer
        | Name::Horseequipcontainer
        | Name::Furnaceingredientcontainer
        | Name::Furnacefuelcontainer
        | Name::Furnaceresultcontainer
        | Name::Blastfurnaceingredientcontainer
        | Name::Smokeringredientcontainer
        | Name::Brewingstandinputcontainer
        | Name::Brewingstandresultcontainer
        | Name::Brewingstandfuelcontainer => Place::Open(slot),
        _ => Place::Ui(slot),
    }
}

/// The network ids of the stacks the server told the client of.
#[derive(Debug, Default)]
pub(crate) struct Stacks {
    ids: HashMap<Place, i32>,
    /// The recipe ids of the last trade screen's offers, in their order.
    offers: Vec<u32>,
    /// Those of the last enchanting offers.
    enchants: Vec<u32>,
}

impl Stacks {
    fn set(&mut self, place: Place, stack: &Stack) {
        match stack.net_id_variant.filter(|_| stack.id != 0) {
            Some(id) => self.ids.insert(place, id),
            None => self.ids.remove(&place),
        };
    }

    fn in_window(window: u32, name: &FullContainerName, slot: u8) -> Place {
        match window {
            WINDOW_INVENTORY => Place::Main(slot),
            WINDOW_OFFHAND => Place::Offhand,
            WINDOW_ARMOR => Place::Armor(slot),
            WINDOW_UI => Place::Ui(slot),
            _ if name.container_name == Name::Dynamiccontainer => place(name, slot),
            _ => Place::Open(slot),
        }
    }

    pub(crate) fn content(&mut self, packet: &InventoryContentPacket) {
        for (slot, stack) in (0..=u8::MAX).zip(&packet.slots) {
            let place = Self::in_window(packet.container_id, &packet.full_container_name, slot);
            self.set(place, stack);
        }
    }

    pub(crate) fn slot(&mut self, packet: &InventorySlotPacket) {
        let Ok(slot) = u8::try_from(packet.slot) else {
            return;
        };
        let name = packet.full_container_name.clone().unwrap_or_default();
        let place = Self::in_window(u32::from(packet.container_id), &name, slot);
        self.set(place, &packet.item);
    }

    pub(crate) fn answer(&mut self, packet: &ItemStackResponsePacket) {
        for container in packet
            .responses
            .iter()
            .flat_map(|response| response.containers.iter().flatten())
        {
            for slot in &container.slots {
                let place = place(&container.full_container_name, slot.slot);
                match &slot.item_stack_net_id {
                    Some(id) if slot.amount > 0 => self.ids.insert(place, id.id),
                    _ => self.ids.remove(&place),
                };
            }
        }
    }

    /// The offers of an `UpdateTrade`'s data.
    pub(crate) fn trade(&mut self, data: &[u8]) -> Result<()> {
        let (_, mut root) = nbt::read(data)?;
        let Some(Tag::List(_, offers)) = root.get_mut("Recipes") else {
            bail!("a trade screen without offers");
        };
        self.offers = offers
            .iter_mut()
            .map(|offer| match offer.get_mut("netId") {
                Some(Tag::Int(id)) => Ok(u32::try_from(*id)?),
                _ => bail!("an offer without its id"),
            })
            .collect::<Result<_>>()?;
        Ok(())
    }

    /// The recipe ids of enchanting offers.
    pub(crate) fn enchanting(&mut self, ids: impl Iterator<Item = u32>) {
        self.enchants = ids.collect();
    }

    /// A recipe id, `offer:N` or `enchant:N`.
    fn recipe(&self, text: &str) -> Result<Recipe> {
        let (offers, index) = match text.split_once(':') {
            Some(("offer", index)) => (&self.offers, index),
            Some(("enchant", index)) => (&self.enchants, index),
            _ => {
                return Ok(Recipe {
                    raw_id: text.parse()?,
                });
            }
        };
        let raw_id = *offers
            .get(index.parse::<usize>()?)
            .context("the screen has no such offer")?;
        Ok(Recipe { raw_id })
    }

    fn id(&self, name: &FullContainerName, slot: u8) -> i32 {
        self.ids.get(&place(name, slot)).copied().unwrap_or(0)
    }
}

/// A request ready to be sent.
#[derive(Debug)]
pub(crate) struct Built {
    pub id: i32,
    pub actions: Vec<Action>,
    /// What an anvil is to call its result.
    pub names: Vec<String>,
}

/// The words of a `request` order, up to its last ` ;`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequestOrder(Vec<Vec<Vec<String>>>);

impl RequestOrder {
    /// The requests of a chat line; whatever follows the last `;` is not
    /// part of the order.
    pub(crate) fn parse<'a>(words: impl Iterator<Item = &'a str>) -> Option<Self> {
        let mut requests = vec![Vec::new()];
        let mut action = Vec::new();
        for word in words {
            match word {
                ";" => requests.last_mut()?.push(std::mem::take(&mut action)),
                "|" => requests.push(Vec::new()),
                _ => action.push(word.to_owned()),
            }
        }
        let actions: usize = requests.iter().map(Vec::len).sum();
        let whole = requests.iter().flatten().all(|action| !action.is_empty())
            && requests.iter().all(|request| !request.is_empty());
        (whole && requests.len() <= MAX_REQUESTS && actions <= MAX_ACTIONS)
            .then_some(Self(requests))
    }

    /// The actions of every request, with an id for each from `next_id`.
    pub(crate) fn build(
        &self,
        stacks: &Stacks,
        mut next_id: impl FnMut() -> Result<i32>,
    ) -> Result<Vec<Built>> {
        let mut previous = 0;
        let mut out = Vec::with_capacity(self.0.len());
        for request in &self.0 {
            let id = next_id()?;
            let ids = Ids {
                stacks,
                own: id,
                previous,
            };
            let actions = request
                .iter()
                .map(|words| {
                    ids.action(words)
                        .with_context(|| format!("request action `{}`", words.join(" ")))
                })
                .collect::<Result<_>>()?;
            let names = request
                .iter()
                .filter(|words| words[0] == "rename")
                .filter_map(|words| words.get(1).cloned())
                .collect();
            out.push(Built { id, actions, names });
            previous = id;
        }
        Ok(out)
    }
}

/// What a slot's network id may refer to.
struct Ids<'a> {
    stacks: &'a Stacks,
    own: i32,
    previous: i32,
}

impl Ids<'_> {
    fn slot(&self, text: &str) -> Result<Slot> {
        let (text, id) = match text.split_once('@') {
            Some((text, id)) => (text, Some(id)),
            None => (text, None),
        };
        let (container, slot) = text.split_once(':').context("a slot is CONTAINER:SLOT")?;
        let (container, dynamic) = match container.split_once('#') {
            Some((name, id)) => (name, Some(id.parse()?)),
            None => (container, None),
        };
        let container_name = CONTAINERS
            .iter()
            .find(|(name, _)| *name == container)
            .map(|(_, name)| *name)
            .with_context(|| format!("unknown container {container}"))?;
        let name = FullContainerName {
            container_name,
            dynamic_id: dynamic,
        };
        let slot = slot.parse()?;
        let net_id_variant = match id {
            None => self.stacks.id(&name, slot),
            Some("self") => self.own,
            Some("prev") => self.previous,
            Some(id) => id.parse()?,
        };
        Ok(Slot {
            fullcontainername: name,
            slot,
            net_id_variant,
        })
    }

    fn action(&self, words: &[String]) -> Result<Action> {
        let mut words = words.iter().map(String::as_str);
        let kind = words.next().context("no action")?;
        let mut next = || words.next().context("a word is missing");
        let action = match kind {
            "take" => Action::TakeActionData(ItemStackRequestCerealTakeActionData {
                actiontype: Kind::Take,
                amount: next()?.parse()?,
                source: self.slot(next()?)?,
                destination: self.slot(next()?)?,
            }),
            "place" => Action::PlaceActionData(ItemStackRequestCerealPlaceActionData {
                actiontype: Kind::Place,
                amount: next()?.parse()?,
                source: self.slot(next()?)?,
                destination: self.slot(next()?)?,
            }),
            "swap" => Action::SwapActionData(ItemStackRequestCerealSwapActionData {
                actiontype: Kind::Swap,
                source: self.slot(next()?)?,
                destination: self.slot(next()?)?,
            }),
            "drop" => Action::DropActionData(ItemStackRequestCerealDropActionData {
                actiontype: Kind::Drop,
                amount: next()?.parse()?,
                source: self.slot(next()?)?,
                randomly: false,
            }),
            "destroy" => Action::DestroyActionData(ItemStackRequestCerealDestroyActionData {
                actiontype: Kind::Destroy,
                amount: next()?.parse()?,
                source: self.slot(next()?)?,
            }),
            "consume" => Action::ConsumeActionData(ItemStackRequestCerealConsumeActionData {
                actiontype: Kind::Consume,
                amount: next()?.parse()?,
                source: self.slot(next()?)?,
            }),
            "create" => Action::CreateActionData(ItemStackRequestCerealCreateActionData {
                actiontype: Kind::Create,
                results_index: next()?.parse()?,
            }),
            "craft" => Action::CraftRecipeActionData(ItemStackRequestCerealCraftRecipeActionData {
                actiontype: Kind::Craftrecipe,
                recipe_net_id: self.stacks.recipe(next()?)?,
                numberofrequestedcrafts: next()?.parse()?,
            }),
            // Without the ingredients the client counts on: BDS knows them.
            "auto" => {
                Action::CraftRecipeAutoActionData(ItemStackRequestCerealCraftRecipeAutoActionData {
                    actiontype: Kind::Craftrecipeauto,
                    recipe_net_id: self.stacks.recipe(next()?)?,
                    numberofrequestedcrafts: next()?.parse()?,
                    ingredients: Vec::new(),
                })
            }
            "optional" => Action::CraftRecipeOptionalActionData(
                ItemStackRequestCerealCraftRecipeOptionalActionData {
                    actiontype: Kind::Craftrecipeoptional,
                    recipe_net_id: self.stacks.recipe(next()?)?,
                    filtered_string_index: next()?.parse()?,
                },
            ),
            "grind" => Action::CraftRepairAndDisenchantActionData(
                ItemStackRequestCerealCraftRepairAndDisenchantActionData {
                    actiontype: Kind::Craftrepairanddisenchant,
                    recipe_net_id: self.slot(next()?)?.net_id_variant,
                    numberofrequestedcrafts: 1,
                    ..Default::default()
                },
            ),
            // The name goes with the request's strings, the first of them.
            "rename" => {
                next()?;
                Action::CraftRecipeOptionalActionData(
                    ItemStackRequestCerealCraftRecipeOptionalActionData {
                        actiontype: Kind::Craftrecipeoptional,
                        ..Default::default()
                    },
                )
            }
            "creative" => {
                Action::CraftCreativeActionData(ItemStackRequestCerealCraftCreativeActionData {
                    actiontype: Kind::Craftcreative,
                    creative_item_net_id: next()?.parse()?,
                    numberofrequestedcrafts: next()?.parse()?,
                })
            }
            "beacon" => {
                Action::BeaconPaymentActionData(ItemStackRequestCerealBeaconPaymentActionData {
                    actiontype: Kind::Screenbeaconpayment,
                    primary_effect_id: next()?.parse()?,
                    secondary_effect_id: next()?.parse()?,
                })
            }
            _ => bail!("unknown action"),
        };
        ensure!(words.next().is_none(), "words left over");
        Ok(action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(text: &str) -> Option<RequestOrder> {
        RequestOrder::parse(text.split_whitespace())
    }

    fn known() -> Stacks {
        let stack = |id: i16, net: i32| Stack {
            id,
            net_id_variant: Some(net),
            ..Default::default()
        };
        let mut stacks = Stacks::default();
        stacks.content(&InventoryContentPacket {
            container_id: WINDOW_INVENTORY,
            slots: vec![stack(5, 11), stack(0, 0), stack(6, 13)],
            ..Default::default()
        });
        stacks
    }

    #[test]
    fn a_trade_reads_as_the_requests_a_client_sends() {
        let text = "place 12 hotbar:2 trade1:4 ; | craft 3 1 ; consume 12 trade1:4@prev ; \
                    take 1 created:50@self hotbar:1 ; \" }";
        let mut next = 1;
        let built = order(text)
            .unwrap()
            .build(&known(), || {
                next -= 2;
                Ok(next)
            })
            .unwrap();
        assert_eq!(built.iter().map(|it| it.id).collect::<Vec<_>>(), [-1, -3]);
        let Action::PlaceActionData(place) = &built[0].actions[0] else {
            panic!("expected a place");
        };
        assert_eq!((place.amount, place.source.net_id_variant), (12, 13));
        assert_eq!(place.destination.net_id_variant, 0);
        let Action::ConsumeActionData(consume) = &built[1].actions[1] else {
            panic!("expected a consume");
        };
        assert_eq!(consume.source.net_id_variant, -1);
        let Action::TakeActionData(take) = &built[1].actions[2] else {
            panic!("expected a take");
        };
        assert_eq!(take.source.net_id_variant, -3);
    }

    #[test]
    fn a_beacon_is_paid_by_naming_two_effects() {
        let paid = order("beacon 1 10 ; destroy 1 beacon:27 ;").unwrap();
        let built = paid.build(&known(), || Ok(-1)).unwrap();
        let Action::BeaconPaymentActionData(payment) = &built[0].actions[0] else {
            panic!("expected a payment");
        };
        assert_eq!(
            (payment.primary_effect_id, payment.secondary_effect_id),
            (1, 10)
        );
    }

    #[test]
    fn a_name_goes_with_its_request() {
        let mut stacks = known();
        stacks.enchanting([90, 91].into_iter());
        let text = "rename sword-3 ; | grind hotbar:2 ; | craft enchant:1 1 ;";
        let built = order(text).unwrap().build(&stacks, || Ok(-1)).unwrap();
        assert_eq!(built[0].names, ["sword-3"]);
        assert!(built[1].names.is_empty());
        let Action::CraftRepairAndDisenchantActionData(ground) = &built[1].actions[0] else {
            panic!("expected a grindstone's craft");
        };
        assert_eq!(ground.recipe_net_id, 13);
        let Action::CraftRecipeActionData(craft) = &built[2].actions[0] else {
            panic!("expected a craft");
        };
        assert_eq!(craft.recipe_net_id.raw_id, 91);
    }

    #[test]
    fn an_offer_is_named_by_its_place() {
        let offer = |id| Tag::Compound(vec![("netId".into(), Tag::Int(id))]);
        let screen = Tag::Compound(vec![(
            "Recipes".into(),
            Tag::List(10, vec![offer(71), offer(72)]),
        )]);
        let mut stacks = known();
        stacks.trade(&nbt::write("", &screen)).unwrap();
        let made = order("craft offer:1 2 ;").unwrap();
        let built = made.build(&stacks, || Ok(-1)).unwrap();
        let Action::CraftRecipeActionData(craft) = &built[0].actions[0] else {
            panic!("expected a craft");
        };
        assert_eq!(craft.recipe_net_id.raw_id, 72);
        let missing = order("craft offer:2 1 ;").unwrap();
        assert!(missing.build(&stacks, || Ok(-1)).is_err());
    }

    #[test]
    fn an_order_without_actions_or_with_unknown_words_is_refused() {
        assert_eq!(order(""), None);
        assert_eq!(order("place 1 hotbar:0 cursor:0 ; | \" }"), None);
        for text in [
            "place 1 hotbar:0 ;",
            "place 1 pocket:0 cursor:0 ;",
            "swap hotbar:0 hotbar:1 hotbar:2 ;",
        ] {
            let built = order(text).unwrap().build(&known(), || Ok(-1));
            assert!(built.is_err(), "{text}");
        }
    }
}
