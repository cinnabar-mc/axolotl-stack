//! Bundles through the server's packets: what a player is shown of them, items
//! in and out by `ItemStackRequest`, and what a client must not get away with.
//! No capture shows BDS with a filled bundle; the rules are the packs'.

use super::*;
use crate::entity::components::HeldSlot;
use crate::item::bundle::{contents, with_contents};
use crate::protection::{Protection, Tier};
use crate::server::game::RequestIdAssignments;
use crate::server::game::inventory::bundles::show_bundles;
use crate::server::game::item_use::{ItemUseQueue, UseRequest, apply_item_use};
use crate::server::game::types::ServerConfigResource;
use jolyne::valentine::{
    ItemStackRequestCerealDropActionData, ItemStackRequestCerealSwapActionData,
    ItemStackResponseInfo,
};
use rand::SeedableRng;
use rand::rngs::StdRng;

const MAIN: Name = Name::Combinedhotbarandinventorycontainer;
const CHEST: IVec3 = IVec3::new(2, 64, 2);

/// A slot as a client names it: its container, the bundle it is in, its number
/// and the stack ID there.
#[derive(Debug, Clone, Copy)]
struct At(Name, Option<i32>, u8, i32);

const fn main(slot: u8, id: i32) -> At {
    At(MAIN, None, slot, id)
}

const fn inside(bundle: i32, slot: u8, id: i32) -> At {
    At(Name::Dynamiccontainer, Some(bundle), slot, id)
}

fn info(At(container_name, bundle, slot, id): At) -> ItemStackRequestCerealSlotInfoData {
    ItemStackRequestCerealSlotInfoData {
        fullcontainername: FullContainerName {
            container_name,
            dynamic_id: bundle.map(|id| id as u32),
        },
        slot,
        net_id_variant: id,
    }
}

fn take(amount: u8, from: At, to: At) -> Action {
    Action::TakeActionData(ItemStackRequestCerealTakeActionData {
        amount,
        source: info(from),
        destination: info(to),
        ..Default::default()
    })
}

fn swap(from: At, to: At) -> Action {
    Action::SwapActionData(ItemStackRequestCerealSwapActionData {
        source: info(from),
        destination: info(to),
        ..Default::default()
    })
}

fn throw(amount: u8, from: At) -> Action {
    Action::DropActionData(ItemStackRequestCerealDropActionData {
        amount,
        source: info(from),
        ..Default::default()
    })
}

impl Harness {
    fn open_inventory(&mut self) {
        let player = self.player;
        let mut windows = self.world().get_mut::<ContainerWindows>(player).unwrap();
        windows.open(ScreenKind::Inventory);
    }

    fn show(&mut self) -> Vec<McpePacketData> {
        let mut schedule = Schedule::default();
        schedule.add_systems(show_bundles);
        schedule.run(self.world());
        self.packets()
    }

    fn request(&mut self, actions: Vec<Action>) -> ItemStackResponseInfo {
        let id = self.next_request;
        self.next_request -= 2;
        self.packets();
        self.run_inventory(InventoryAction::ItemStackRequest(ItemStackRequestPacket {
            requests: vec![ItemStackRequestPacketDataRequestData {
                client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 { id },
                actions,
                ..Default::default()
            }],
        }));
        self.packets()
            .into_iter()
            .find_map(|packet| match packet {
                McpePacketData::ItemStackResponsePacket(answer) => {
                    answer.responses.into_iter().next()
                }
                _ => None,
            })
            .expect("one response")
    }

    fn does(&mut self, actions: Vec<Action>) -> ItemStackResponseInfo {
        let answer = self.request(actions);
        assert_eq!(answer.result, Status::Success);
        answer
    }

    fn put(&mut self, slot: usize, stack: ItemStack) -> i32 {
        let player = self.player;
        let mut main = self.world().get_mut::<MainInventory>(player).unwrap();
        main.0.set_item(slot, stack.with_net_id(0)).unwrap();
        main.0.item(slot).unwrap().net_id
    }
}

/// The filled slots of a bundle: slot, item, count.
fn held(bundle: &ItemStack) -> Vec<(usize, String, u8)> {
    contents(
        bundle,
        &crate::item::test_support::VANILLA,
        BlockRegistry::vanilla(),
    )
    .expect("readable")
    .iter()
    .enumerate()
    .filter(|(_, stack)| !stack.is_empty())
    .map(|(slot, stack)| (slot, stack.item_id().to_owned(), stack.count))
    .collect()
}

fn stone(slot: usize, count: u8) -> (usize, String, u8) {
    (slot, "minecraft:stone".to_owned(), count)
}

/// The insides `packets` show: the bundle, and the filled slots with their IDs.
fn shown(packets: &[McpePacketData]) -> Vec<(u32, Vec<(usize, i32)>)> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::InventoryContentPacket(content) if content.container_id == 125 => {
                let name = &content.full_container_name;
                assert_eq!(name.container_name, Name::Dynamiccontainer);
                assert_eq!(content.slots.len(), 64);
                assert_eq!(
                    content.storage_item.net_id_variant.map(|id| id as u32),
                    name.dynamic_id
                );
                let filled = content.slots.iter().enumerate();
                let filled = filled.filter(|(_, item)| item.id != 0);
                let filled = filled.map(|(slot, item)| (slot, item.net_id_variant.unwrap()));
                Some((name.dynamic_id.unwrap(), filled.collect()))
            }
            _ => None,
        })
        .collect()
}

fn cleaned_up(packets: &[McpePacketData]) -> Vec<u32> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::ContainerRegistryCleanupPacket(cleanup) => Some(cleanup),
            _ => None,
        })
        .flat_map(|cleanup| &cleanup.removed_containers)
        .map(|name| name.dynamic_id.unwrap())
        .collect()
}

#[test]
fn a_stack_goes_into_a_bundle_and_comes_out_again() {
    with_world(GameMode::Survival, |h| {
        let bundle = h.give(0, "minecraft:bundle", 1);
        let stones = h.give(1, "minecraft:stone", 20);
        h.open_inventory();
        assert_eq!(shown(&h.show()), [(bundle as u32, vec![])]);

        let answer = h.does(vec![take(20, main(1, stones), inside(bundle, 0, 0))]);
        let containers = answer.containers.unwrap();
        let name = &containers[1].full_container_name;
        assert_eq!(name.dynamic_id, Some(bundle as u32));
        assert_eq!(containers[1].slots[0].amount, 20);
        assert!(h.main_slot(1).is_empty());
        assert_eq!(h.main_slot(0).net_id, bundle);
        assert_eq!(held(&h.main_slot(0)), [stone(0, 20)]);
        assert!(shown(&h.show()).is_empty(), "the client knows what it did");

        h.does(vec![take(5, inside(bundle, 0, stones), main(2, 0))]);
        assert_eq!(held(&h.main_slot(0)), [stone(0, 15)]);
        assert_eq!(h.main_slot(2).count, 5);

        // Out of the hand and gone: the client may forget it, and what is in it
        // lies on the ground with it.
        h.does(vec![throw(1, main(0, bundle))]);
        assert_eq!(cleaned_up(&h.show()), [bundle as u32]);
        let mut lying = h.world().query::<&ItemEntityStack>();
        let lying: Vec<ItemStack> = lying.iter(h.world()).map(|item| item.0.clone()).collect();
        assert_eq!(lying.len(), 1);
        assert_eq!(held(&lying[0]), [stone(0, 15)]);
    });
}

#[test]
fn a_bundle_takes_what_it_can_carry_and_nothing_banned() {
    with_world(GameMode::Survival, |h| {
        let bundle = h.give(0, "minecraft:bundle", 1);
        let one = h.give(1, "minecraft:stone", 1);
        let pearls = h.give(2, "minecraft:ender_pearl", 16);
        let sword = h.give(3, "minecraft:diamond_sword", 1);
        let dyed = h.give(4, "minecraft:red_shulker_box", 1);
        h.open_inventory();
        h.show();
        h.does(vec![take(1, main(1, one), inside(bundle, 0, 0))]);
        // 63 are left, and a pearl weighs 4.
        h.does(vec![take(16, main(2, pearls), inside(bundle, 1, 0))]);
        assert_eq!(h.main_slot(2).count, 1);
        for (slot, id) in [(2, pearls), (3, sword), (4, dyed)] {
            let refused = h.request(vec![take(1, main(slot, id), inside(bundle, 2, 0))]);
            assert_eq!(refused.result, Status::Cannotplaceitem, "slot {slot}");
        }
        // Not by a swap either.
        let refused = h.request(vec![swap(main(3, sword), inside(bundle, 0, one))]);
        assert_eq!(refused.result, Status::Cannotswapitem);
        assert_eq!(held(&h.main_slot(0)).len(), 2);
    });
}

/// A bundle in a bundle is full of what it holds; one can never be in itself,
/// and nobody works in one that lies in another.
#[test]
fn bundles_nest_with_what_they_hold_but_never_in_themselves() {
    with_world(GameMode::Survival, |h| {
        let outer = h.give(0, "minecraft:bundle", 1);
        let inner = h.give(1, "minecraft:red_bundle", 1);
        let stones = h.give(2, "minecraft:stone", 40);
        h.open_inventory();
        h.show();
        let own = h.request(vec![take(1, main(0, outer), inside(outer, 0, 0))]);
        assert_eq!(own.result, Status::Cannotplaceitem);
        // Filled and put away in one request.
        h.does(vec![
            take(40, main(2, stones), inside(inner, 0, 0)),
            take(1, main(1, inner), inside(outer, 0, 0)),
        ]);
        assert!(h.main_slot(1).is_empty() && h.main_slot(2).is_empty());
        let full = h.main_slot(0);
        assert_eq!(held(&full), [(0, "minecraft:red_bundle".to_owned(), 1)]);
        // 4 for the red one and its 40 leave 20.
        let more = h.give(3, "minecraft:stone", 64);
        h.does(vec![take(64, main(3, more), inside(outer, 1, 0))]);
        assert_eq!(h.main_slot(3).count, 44);
        let nested = h.request(vec![take(1, inside(inner, 0, stones), main(4, 0))]);
        assert_eq!(nested.result, Status::Failedtovalidatesrcslot);

        h.does(vec![take(1, inside(outer, 0, inner), main(1, 0))]);
        assert_eq!(held(&h.main_slot(1)), [stone(0, 40)]);
        assert_eq!(held(&h.main_slot(0)), [stone(1, 20)]);
    });
}

#[test]
fn a_bundle_in_a_chest_is_worked_in_there_and_others_see_it() {
    with_world(GameMode::Survival, |h| {
        h.place(CHEST, "minecraft:chest", &[north()]);
        let bundle = h.give(0, "minecraft:bundle", 1);
        let stones = h.give(1, "minecraft:stone", 9);
        h.open(CHEST);
        h.show();
        let chest = At(Name::Levelentitycontainer, None, 5, 0);
        h.does(vec![take(1, main(0, bundle), chest)]);
        h.show();
        h.does(vec![take(9, main(1, stones), inside(bundle, 0, 0))]);
        let saved = h.saved(CHEST);
        assert_eq!(held(saved.items.item(5).unwrap()), [stone(0, 9)]);

        // Somebody else takes some of it out: the inside is sent again.
        let live = container(h.world(), CHEST)
            .unwrap()
            .items
            .item(5)
            .unwrap()
            .clone();
        let left = with_contents(&live, &[stack("minecraft:stone", 2)]).unwrap();
        container_mut(h.world(), CHEST)
            .unwrap()
            .items
            .set_item(5, left)
            .unwrap();
        // What the client believes is in it no longer counts.
        let stale = h.request(vec![take(9, inside(bundle, 0, stones), main(2, 0))]);
        assert_eq!(stale.result, Status::Failedtovalidatesrcslot);
        let again = shown(&h.show());
        assert_eq!(again.len(), 1);
        let (id, slots) = &again[0];
        assert_eq!((*id, slots.len()), (bundle as u32, 1));
        h.does(vec![take(2, inside(bundle, 0, slots[0].1), main(2, 0))]);
        assert_eq!(h.main_slot(2).count, 2);
        h.close();
        assert_eq!(cleaned_up(&h.show()), [bundle as u32]);
    });
}

#[test]
fn only_a_bundle_the_player_was_shown_and_can_reach_has_slots() {
    with_world(GameMode::Survival, |h| {
        let bundle = h.give(0, "minecraft:bundle", 1);
        let stones = h.give(1, "minecraft:stone", 9);
        let into = |bundle, slot| vec![take(9, main(1, stones), inside(bundle, slot, 0))];
        h.open_inventory();
        // Not shown yet.
        assert_eq!(
            h.request(into(bundle, 0)).result,
            Status::Failedtovalidatedstslot
        );
        h.show();
        for (id, slot) in [
            (bundle + 1_000_000, 0),
            (-1, 0),
            (0, 0),
            (stones, 0),
            (bundle, 64),
        ] {
            let answer = h.request(into(id, slot));
            assert_eq!(
                answer.result,
                Status::Failedtovalidatedstslot,
                "{id} {slot}"
            );
        }
        // An ID on a container that is no bundle's.
        let forged = At(MAIN, Some(bundle), 5, 0);
        let answer = h.request(vec![take(9, main(1, stones), forged)]);
        assert_eq!(answer.result, Status::Failedtovalidatedstslot);
        h.close();
        assert_eq!(
            h.request(into(bundle, 0)).result,
            Status::Failedtovalidatesrcslot
        );
        assert_eq!(h.main_slot(1).count, 9);
        assert!(held(&h.main_slot(0)).is_empty());
    });
}

/// More data than an item may have does not go in, and everything stays.
#[test]
fn a_bundle_is_bounded_in_data() {
    use crate::item::enchant::with_item_tag;
    use zuri_nbt::{NBTTag, tag};
    with_world(GameMode::Survival, |h| {
        let bundle = h.give(0, "minecraft:bundle", 1);
        let text = NBTTag::String(tag::String("x".repeat(40_000)));
        let tag = tag::Compound([("t".to_owned(), text)].into_iter().collect());
        let long = with_item_tag(&stack("minecraft:stone", 1), tag);
        let first = h.put(1, long.clone());
        let second = h.put(2, long);
        h.open_inventory();
        h.show();
        h.does(vec![take(1, main(1, first), inside(bundle, 0, 0))]);
        let refused = h.request(vec![take(1, main(2, second), inside(bundle, 1, 0))]);
        assert_eq!(refused.result, Status::Cannotplaceitem);
        assert_eq!(held(&h.main_slot(0)).len(), 1);
        assert_eq!(h.main_slot(2).net_id, second);
    });
}

#[test]
fn using_a_bundle_throws_what_went_in_last() {
    with_world(GameMode::Survival, |h| {
        let filled = with_contents(
            &stack("minecraft:bundle", 1),
            &[
                stack("minecraft:stone", 3),
                stack("minecraft:ender_pearl", 2),
            ],
        );
        h.put(0, filled.unwrap());
        let player = h.player;
        for (left, thrown) in [(1, 1), (0, 2), (0, 2)] {
            let world = h.world();
            *world.get_mut::<HeldSlot>(player).unwrap() = HeldSlot(0);
            let mut queue = world.get_resource_or_init::<ItemUseQueue>();
            queue.0.push((player, UseRequest::UseAir));
            apply_item_use(world);
            let mut lying = world.query::<&ItemEntityStack>();
            assert_eq!(lying.iter(world).count(), thrown);
            assert_eq!(held(&h.main_slot(0)).len(), left);
        }
        assert_eq!(h.main_slot(0), stack("minecraft:bundle", 1));
    });
}

/// No two stacks the player can name have one stack ID: not those in its slots,
/// nor those it was shown in its bundles.
fn assert_ids_are_distinct(h: &mut Harness, when: &str) {
    let player = h.player;
    let world = h.world();
    let main = world.get::<MainInventory>(player).unwrap();
    let ui = world.get::<PlayerUi>(player).unwrap();
    let views = &world.get::<RequestIdAssignments>(player).unwrap().bundles;
    let mut open: Vec<&ItemStack> = main.0.slots().iter().chain(ui.0.slots()).collect();
    let mut seen = std::collections::HashSet::new();
    while let Some(stack) = open.pop() {
        if !stack.is_empty() {
            assert!(
                seen.insert(stack.net_id),
                "{when}: two stacks {}",
                stack.net_id
            );
            open.extend(views.inside(stack).unwrap_or_default());
        }
    }
}

fn count(h: &mut Harness, item: &str) -> u32 {
    let player = h.player;
    let world = h.world();
    let mut open = world
        .get::<MainInventory>(player)
        .unwrap()
        .0
        .slots()
        .to_vec();
    let mut lying = world.query::<&ItemEntityStack>();
    open.extend(lying.iter(world).map(|item| item.0.clone()));
    let mut count = 0;
    while let Some(stack) = open.pop() {
        if stack.item_id() == item {
            count += u32::from(stack.count);
        }
        if crate::item::bundle::is_bundle(&stack) {
            let items = &crate::item::test_support::VANILLA;
            open.extend(contents(&stack, items, BlockRegistry::vanilla()).unwrap());
        }
    }
    count
}

/// Swapping a bundle in a bundle for its like leaves the outer one's data as it
/// was. What the client was shown of it names a stack that is outside now: it must
/// not be believed, or two bundles go by one ID and one's items end up in both.
#[test]
fn an_old_view_of_a_bundle_gives_no_second_stack_with_its_id() {
    with_world(GameMode::Survival, |h| {
        let empty = stack("minecraft:bundle", 1);
        let outer = h.put(
            0,
            with_contents(&empty, std::slice::from_ref(&empty)).unwrap(),
        );
        let other = h.give(1, "minecraft:red_bundle", 1);
        let twin = h.give(2, "minecraft:bundle", 1);
        let gems = h.give(3, "minecraft:diamond", 64);
        h.open_inventory();
        let views = shown(&h.show());
        let view = views.iter().find(|(id, _)| *id == outer as u32).unwrap();
        let inner = view.1[0].1;
        h.does(vec![
            swap(inside(outer, 0, inner), main(2, twin)),
            take(1, main(0, outer), inside(other, 0, 0)),
        ]);
        assert_eq!(h.main_slot(2).net_id, inner);
        h.does(vec![take(1, inside(other, 0, outer), main(0, 0))]);
        assert_ids_are_distinct(h, "taken out again");
        // The old view is gone, in this tick and after it was shown anew.
        let stale = vec![take(1, inside(outer, 0, inner), main(4, 0))];
        assert_eq!(
            h.request(stale.clone()).result,
            Status::Failedtovalidatesrcslot
        );
        h.show();
        assert_eq!(h.request(stale).result, Status::Failedtovalidatesrcslot);
        assert_ids_are_distinct(h, "shown anew");

        h.does(vec![take(64, main(3, gems), inside(inner, 0, 0))]);
        let split = h.request(vec![
            take(1, inside(inner, 0, gems), main(5, 0)),
            throw(1, main(2, inner)),
            take(1, inside(inner, 0, -1), main(6, 0)),
        ]);
        assert_ne!(split.result, Status::Success, "it was thrown before");
        assert_eq!(count(h, "minecraft:diamond"), 64);
    });
}

/// Should two stacks ever have one ID, neither is worked in.
#[test]
fn an_id_that_two_stacks_have_opens_neither() {
    with_world(GameMode::Survival, |h| {
        let bundle = h.give(0, "minecraft:bundle", 1);
        let stones = h.give(1, "minecraft:stone", 9);
        h.open_inventory();
        h.show();
        let player = h.player;
        let twin = h.main_slot(0);
        let mut main_slots = h.world().get_mut::<MainInventory>(player).unwrap();
        main_slots.0.set_item(2, twin).unwrap();
        let answer = h.request(vec![take(9, main(1, stones), inside(bundle, 0, 0))]);
        assert_eq!(answer.result, Status::Failedtovalidatedstslot);
        assert_eq!(h.main_slot(1).count, 9);
    });
}

/// Every stone there is: loose, in bundles however deep, and on the ground.
fn stones(h: &mut Harness) -> u32 {
    let player = h.player;
    let world = h.world();
    let mut open: Vec<ItemStack> = world
        .get::<MainInventory>(player)
        .unwrap()
        .0
        .slots()
        .to_vec();
    open.extend_from_slice(world.get::<PlayerUi>(player).unwrap().0.slots());
    let mut lying = world.query::<&ItemEntityStack>();
    open.extend(lying.iter(world).map(|item| item.0.clone()));
    let mut count = 0;
    while let Some(stack) = open.pop() {
        if stack.item_id() == "minecraft:stone" {
            count += u32::from(stack.count);
        } else if crate::item::bundle::is_bundle(&stack) {
            let items = &crate::item::test_support::VANILLA;
            open.extend(contents(&stack, items, BlockRegistry::vanilla()).unwrap());
        }
    }
    count
}

/// Whatever a client asks for, in whatever order, no item is made or lost.
#[test]
fn random_requests_keep_every_item() {
    with_world(GameMode::Survival, |h| {
        let mut rng = StdRng::seed_from_u64(143);
        // Alike, one of them with another one in it.
        let empty = stack("minecraft:bundle", 1);
        h.put(
            0,
            with_contents(&empty, std::slice::from_ref(&empty)).unwrap(),
        );
        for slot in 1..3 {
            h.give(slot, "minecraft:bundle", 1);
        }
        for slot in 3..6 {
            h.give(slot, "minecraft:stone", 40);
        }
        h.open_inventory();
        let mut done = 0;
        for round in 0..1500 {
            let mut known = vec![At(Name::Cursorcontainer, None, 0, 0)];
            let slots: Vec<ItemStack> = (0..8).map(|slot| h.main_slot(slot)).collect();
            // Several requests come in one tick.
            if rng.gen_bool(0.4) {
                h.show();
            }
            let player = h.player;
            let ids = h.world().get::<RequestIdAssignments>(player).unwrap();
            for (slot, stack) in slots.iter().enumerate() {
                known.push(main(slot as u8, stack.net_id));
                let slots = ids.bundles.inside(stack).unwrap_or_default().iter();
                for (index, held) in slots.take(4).enumerate() {
                    known.push(inside(stack.net_id, index as u8, held.net_id));
                }
            }
            let cursor = h
                .world()
                .get::<PlayerUi>(player)
                .unwrap()
                .0
                .item(0)
                .unwrap()
                .net_id;
            known[0].3 = cursor;
            // A swap with an empty slot is always refused: most name two stacks.
            let filled: Vec<At> = known.iter().copied().filter(|at| at.3 != 0).collect();
            let request = h.next_request;
            let actions = (0..rng.gen_range(1..5))
                .map(|_| {
                    let mut pick = || {
                        let mut at = known[rng.gen_range(0..known.len())];
                        if rng.gen_bool(0.2) {
                            at.3 = request;
                        }
                        at
                    };
                    let (from, to) = (pick(), pick());
                    match rng.gen_range(0..10) {
                        0 if round % 50 == 0 => throw(1, from),
                        0..3 if rng.gen_bool(0.8) => {
                            swap(from, filled[rng.gen_range(0..filled.len())])
                        }
                        0..3 => swap(from, to),
                        _ => take(rng.gen_range(1..50), from, to),
                    }
                })
                .collect();
            if h.request(actions).result == Status::Success {
                done += 1;
            }
            assert_eq!(stones(h), 120, "round {round}");
            assert_ids_are_distinct(h, &format!("round {round}"));
        }
        // Far under what the seed gives, so a change of the rules does not trip it.
        assert!(done > 3, "only {done} requests did something");
    });
}

const DROPPER: IVec3 = IVec3::new(6, 64, 6);

fn recorded(file: &str) -> serde_json::Map<String, serde_json::Value> {
    let path = format!(
        "{}/../unastar-data/data/measured/technical/{file}.json",
        env!("CARGO_MANIFEST_DIR"),
    );
    let text = std::fs::read_to_string(path).unwrap();
    let recorded: serde_json::Value = serde_json::from_str(&text).unwrap();
    recorded["cases"].as_object().unwrap().clone()
}

/// All of `item` with the player, on the ground and in the containers `boxes`.
fn everywhere(h: &mut Harness, item: &str, boxes: &[IVec3]) -> u32 {
    let items = &crate::item::test_support::VANILLA;
    let mut open: Vec<ItemStack> = Vec::new();
    for pos in boxes {
        open.extend(h.saved(*pos).items.slots().iter().cloned());
    }
    let mut sum = count(h, item);
    while let Some(stack) = open.pop() {
        if stack.item_id() == item {
            sum += u32::from(stack.count);
        }
        if crate::item::bundle::is_bundle(&stack) {
            open.extend(contents(&stack, items, BlockRegistry::vanilla()).unwrap());
        }
    }
    sum
}

/// A dropper that holds a bundle of 7 diamonds and 3 emeralds, with `front` before it, and
/// its window open. The bundle's id and those of what is in it; the player has 20 apples.
fn bundle_in_a_dropper(h: &mut Harness, tier: Tier, front: Option<&str>) -> (i32, [i32; 2], i32) {
    let mut config = h.world().resource_mut::<ServerConfigResource>();
    config.0.protection = Protection::of_tier(tier);
    h.world()
        .insert_resource(crate::entity::EntityRandom::seeded(7));
    let east = [("facing_direction", StateValue::Int(5))];
    h.place(DROPPER, "minecraft:dropper", &east);
    if let Some(front) = front {
        h.place(DROPPER + IVec3::X, front, &[]);
    }
    let held = [stack("minecraft:diamond", 7), stack("minecraft:emerald", 3)];
    let bundle = with_contents(&stack("minecraft:bundle", 1), &held).unwrap();
    assert!(command_set_container_slot(
        h.world(),
        DROPPER,
        0,
        bundle.into_slot()
    ));
    let apples = h.give(0, "minecraft:apple", 20);
    h.open(DROPPER);
    let seen = shown(&h.show());
    let [(id, slots)] = &seen[..] else {
        panic!("one bundle is shown: {seen:?}");
    };
    (*id as i32, [slots[0].1, slots[1].1], apples)
}

fn shoot(h: &mut Harness) {
    triggered(h.world(), DROPPER);
    h.tick(4);
    h.show();
}

/// A player who has a dropper open takes a stack out of its bundle in each tick about the one
/// in which it passes the bundle on (`technical/bundle_dropper.json`, 27 scenes): with
/// `vanilla` the stack comes a second time when BDS gave it so, else never.
#[test]
fn a_dropper_passes_a_bundle_on_that_is_still_open_as_on_bds() {
    with_world(GameMode::Survival, |h| {
        let mut doubled = 0;
        for (name, case) in recorded("bundle_dropper") {
            let front = match name.split(", ").nth(1).unwrap() {
                "chest" => Some("minecraft:chest"),
                "hopper" => Some("minecraft:hopper"),
                _ => None,
            };
            // Both runs agree but for the tick the request came in.
            let rows = |run: usize| {
                let own = case
                    .get("only")
                    .map(|only| only[run].as_array().unwrap().clone());
                let mut rows = case["rows"].as_array().unwrap().clone();
                rows.extend(own.unwrap_or_default());
                rows
            };
            for run in [0, 1] {
                let rows = rows(run);
                let grew = rows.iter().any(|row| row[1] == "OTHER");
                let took = rows.iter().filter(|row| row[1] == "carried");
                let took = took
                    .filter_map(|row| row[0].as_u64())
                    .find(|tick| *tick > 19);
                let fired = rows.iter().filter(|row| row[1] == "in dropper");
                let fired = fired.filter_map(|row| row[0].as_u64()).max().unwrap();
                // In the tick of the shot itself either may be first.
                if took == Some(fired) {
                    continue;
                }
                let after = took.is_none_or(|tick| tick > fired);
                for tier in Tier::ALL {
                    let (bundle, [diamonds, _], _) = bundle_in_a_dropper(h, tier, front);
                    let mut boxes = vec![DROPPER];
                    boxes.extend(front.map(|_| DROPPER + IVec3::X));
                    if after {
                        shoot(h);
                    }
                    let answer = h.request(vec![take(7, inside(bundle, 0, diamonds), main(3, 0))]);
                    if !after {
                        shoot(h);
                    }
                    let open = tier == Tier::Vanilla;
                    let gives = !after || open && took.is_some();
                    assert_eq!(answer.result == Status::Success, gives, "{name}, {tier:?}");
                    let total = everywhere(h, "minecraft:diamond", &boxes);
                    let expected = if open && grew { 14 } else { 7 };
                    assert_eq!(total, expected, "{name}, {tier:?}");
                    doubled += u32::from(total > 7);
                    assert_eq!(everywhere(h, "minecraft:emerald", &boxes), 3, "{name}");
                    h.close();
                    clear_up(h);
                }
            }
        }
        assert!(doubled >= 6, "{doubled}");
    });
}

fn clear_up(h: &mut Harness) {
    for pos in [DROPPER, DROPPER + IVec3::X, DROPPER - IVec3::Y] {
        h.place(pos, "minecraft:air", &[]);
    }
    let player = h.player;
    let world = h.world();
    let lying: Vec<Entity> = world
        .query_filtered::<Entity, With<ItemEntityStack>>()
        .iter(world)
        .collect();
    for item in lying {
        world.despawn(item);
    }
    let mut bag = world.get_mut::<MainInventory>(player).unwrap();
    for slot in 0..36 {
        bag.0.set_item(slot, ItemStack::empty()).unwrap();
    }
    let mut ids = world.get_mut::<RequestIdAssignments>(player).unwrap();
    ids.bundles = Default::default();
    h.packets();
}

/// Long after the shot, the window still open or opened again: what BDS gave a second time
/// (`technical/bundle_dropper_late.json`) comes twice with `vanilla`, and nothing in the
/// other tiers. A bundle a hopper took is gone everywhere.
#[test]
fn a_bundle_that_went_on_stays_open_for_long_as_on_bds() {
    with_world(GameMode::Survival, |h| {
        for (name, case) in recorded("bundle_dropper_late") {
            // `apple*20 bundle*1 diamond*7 emerald*3 / in the boxes: ...`; the first of a
            // scene's two items is the one there were 7 of.
            let sums = |tick: u64| -> std::collections::BTreeMap<String, u32> {
                let rows = case["rows"].as_array().unwrap().iter();
                let mut rows = rows.filter(|row| row[1] == "sum" && row[0] == tick);
                let sum = rows.next().unwrap()[2].as_str().unwrap();
                let (sum, _) = sum.split_once(" / ").unwrap();
                sum.split(' ')
                    .map(|item| item.split_once('*').unwrap())
                    .map(|(item, count)| (item.to_owned(), count.parse().unwrap()))
                    .collect()
            };
            let (before, after) = (sums(10), sums(120));
            let grown = [7, 3].map(|count| {
                let item = before.iter().find(|(_, had)| **had == count).unwrap().0;
                after[item]
            });
            for tier in Tier::ALL {
                let by_a_hopper = name.contains("hopper");
                let front = (!by_a_hopper).then_some("minecraft:chest");
                let (bundle, [seven, three], apples) = bundle_in_a_dropper(h, tier, front);
                let mut boxes = vec![DROPPER];
                if by_a_hopper {
                    h.place(DROPPER - IVec3::Y, "minecraft:hopper", &[]);
                    boxes.push(DROPPER - IVec3::Y);
                    h.tick(20);
                    h.show();
                } else {
                    shoot(h);
                    boxes.push(DROPPER + IVec3::X);
                    h.tick(60);
                }
                assert_eq!(
                    h.saved(boxes[1])
                        .items
                        .slots()
                        .iter()
                        .filter(|s| !s.is_empty())
                        .count(),
                    1
                );
                match name.as_str() {
                    "late, twice" => {
                        h.request(vec![take(7, inside(bundle, 0, seven), main(3, 0))]);
                        h.request(vec![take(3, inside(bundle, 1, three), main(5, 0))]);
                        // Each stack is there once more and no oftener.
                        let again = h.request(vec![take(7, inside(bundle, 0, seven), main(6, 0))]);
                        assert_ne!(again.result, Status::Success);
                    }
                    "late, added" => {
                        h.request(vec![take(5, main(0, apples), inside(bundle, 1, three))]);
                    }
                    "late, swapped" => {
                        h.request(vec![swap(main(0, apples), inside(bundle, 0, seven))]);
                    }
                    "late, dropped" => {
                        h.request(vec![throw(7, inside(bundle, 0, seven))]);
                    }
                    "late, the bundle taken" => {
                        let there = At(Name::Levelentitycontainer, None, 0, bundle);
                        h.request(vec![take(1, there, main(4, 0))]);
                    }
                    name => {
                        if name == "late, reopened" {
                            h.close();
                            h.show();
                            h.open(DROPPER);
                            h.show();
                        }
                        h.request(vec![take(7, inside(bundle, 0, seven), main(3, 0))]);
                    }
                }
                let ours = ["minecraft:diamond", "minecraft:emerald"]
                    .map(|item| everywhere(h, item, &boxes));
                let expected = if tier == Tier::Vanilla { grown } else { [7, 3] };
                assert_eq!(ours, expected, "{name}, {tier:?}");
                if tier != Tier::Vanilla {
                    assert_eq!(everywhere(h, "minecraft:apple", &boxes), 20, "{name}");
                }
                assert_eq!(everywhere(h, "minecraft:bundle", &boxes), 1, "{name}");
                assert_ids_are_distinct(h, &name);
                h.close();
                clear_up(h);
            }
        }
    });
}

/// Two players look into the bundle a dropper passes on: with `vanilla` one of them can go
/// on taking from it, in the other tiers none.
#[test]
fn a_bundle_that_went_on_stays_with_one_player() {
    with_world(GameMode::Survival, |h| {
        for tier in Tier::ALL {
            bundle_in_a_dropper(h, tier, Some("minecraft:chest"));
            let held = &container(h.world(), DROPPER).unwrap().items;
            let bundle = held.item(0).unwrap().clone();
            let player = h.player;
            let world = h.world();
            let views = &world.get::<RequestIdAssignments>(player).unwrap().bundles;
            let slots = views.inside(&bundle).expect("it is shown").to_vec();
            let mut other = RequestIdAssignments::default();
            other.bundles.remember(&bundle, Some(slots));
            let other = world.spawn(other).id();
            shoot(h);
            let world = h.world();
            let left = [player, other].map(|who| {
                let ids = world.get::<RequestIdAssignments>(who).unwrap();
                ids.bundles.left().len()
            });
            let expected = usize::from(tier == Tier::Vanilla);
            assert_eq!(left.iter().sum::<usize>(), expected, "{tier:?}");
            world.despawn(other);
            h.close();
            clear_up(h);
        }
    });
}
