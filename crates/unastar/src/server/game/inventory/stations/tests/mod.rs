//! Station tests: the BDS 1.26.51 captures replayed through the request engine
//! ([`replay`]), rules and requests the captures do not cover ([`crafts`]; in
//! the crafting grid and from the recipe book [`grid`]), and windows, levels,
//! wear and offers in a real server world ([`world`]).

use jolyne::valentine::{
    EnumsContainerEnumName as Name, FullContainerName, ItemStackRequestCerealConsumeActionData,
    ItemStackRequestCerealCraftRecipeActionData,
    ItemStackRequestCerealCraftRecipeOptionalActionData,
    ItemStackRequestCerealCraftRepairAndDisenchantActionData, ItemStackRequestCerealSlotInfoData,
    ItemStackRequestCerealTakeActionData, ItemStackRequestPacketDataRequestData,
    ItemStackRequestPacketDataRequestDataActionsItem as Action,
    TypedClientNetIdstructItemStackRequestIdTagint32T0, TypedServerNetIdstructRecipeNetIdTag,
};

mod crafts;
mod grid;
mod replay;
mod world;

fn slot(name: Name, slot: u8, net_id: i32) -> ItemStackRequestCerealSlotInfoData {
    ItemStackRequestCerealSlotInfoData {
        fullcontainername: FullContainerName {
            container_name: name,
            dynamic_id: None,
        },
        slot,
        net_id_variant: net_id,
    }
}

fn take(
    amount: u8,
    source: ItemStackRequestCerealSlotInfoData,
    destination: ItemStackRequestCerealSlotInfoData,
) -> Action {
    Action::TakeActionData(ItemStackRequestCerealTakeActionData {
        amount,
        source,
        destination,
        ..Default::default()
    })
}

/// Take `amount` of what request `request` created to hotbar slot `to`.
fn take_output(request: i32, amount: u8, to: u8) -> Action {
    take(
        amount,
        slot(Name::Createdoutputcontainer, 50, request),
        slot(Name::Hotbarcontainer, to, 0),
    )
}

fn consume(name: Name, ui_slot: u8, net_id: i32, amount: u8) -> Action {
    Action::ConsumeActionData(ItemStackRequestCerealConsumeActionData {
        amount,
        source: slot(name, ui_slot, net_id),
        ..Default::default()
    })
}

fn craft(net_id: u32, count: u8) -> Action {
    Action::CraftRecipeActionData(ItemStackRequestCerealCraftRecipeActionData {
        recipe_net_id: TypedServerNetIdstructRecipeNetIdTag { raw_id: net_id },
        numberofrequestedcrafts: count,
        ..Default::default()
    })
}

/// Anvil work named by the request's first string.
fn anvil_work() -> Action {
    Action::CraftRecipeOptionalActionData(
        ItemStackRequestCerealCraftRecipeOptionalActionData::default(),
    )
}

fn grind(named: i32) -> Action {
    Action::CraftRepairAndDisenchantActionData(
        ItemStackRequestCerealCraftRepairAndDisenchantActionData {
            recipe_net_id: named,
            numberofrequestedcrafts: 1,
            ..Default::default()
        },
    )
}

fn request(
    id: i32,
    actions: Vec<Action>,
    strings: &[&str],
) -> ItemStackRequestPacketDataRequestData {
    ItemStackRequestPacketDataRequestData {
        client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 { id },
        actions,
        strings_to_filter: strings.iter().map(|text| (*text).into()).collect(),
        ..Default::default()
    }
}
